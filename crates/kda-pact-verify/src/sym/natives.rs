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
    let args: Vec<Val> = args.into_iter().map(|a| super::value::unpack(&mut self.t, a)).collect();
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
  /// on, as an uninterpreted function of them, with uninterpreted failure
  /// conditions: sound, as the native's result and failure depend on its
  /// arguments alone. A counterexample's values for each application are
  /// checked against the VM and corrected until they agree
  /// (`check::refine`).
  fn abstracted(&mut self, span: &Span, native: Builtin, args: &[Val]) -> Option<R<Val>> {
    let tys: Vec<Ty> = args.iter().map(Val::ty).collect::<Option<_>>()?;
    let terms: Vec<TermId> = args.iter().map(Val::term).collect::<Option<_>>()?;
    let sorts: Vec<Sort> = tys.iter().map(sort_of).collect::<Option<_>>()?;
    let (result, fails) = abstract_result(native, &tys)?;
    if native == Builtin::IsPrincipal
      && let crate::smt::term::Node::App(f, _) = self.t.node(terms[0])
      && self.t.fun(*f).name == "principal"
    {
      return Some(Ok(Val::Bool(self.t.tru())));
    }
    let rs = sort_of(&result)?;
    let tags: Vec<String> = sorts.iter().map(crate::smt::print_sort).collect();
    let base = crate::smt::term::sanitize(&format!("{}__{}", native.name(), tags.join("_")));
    let f = self.t.declare(&base, sorts.clone(), rs);
    let value = Val::of(&result, self.t.app(f, terms.clone()));
    let fails = fails && !never_fails(native);
    let failures = if fails {
      let u = self.t.declare(&format!("{base}__user"), sorts.clone(), Sort::Bool);
      let x = self.t.declare(&format!("{base}__fatal"), sorts, Sort::Bool);
      let user = self.t.app(u, terms.clone());
      let fatal = self.t.app(x, terms);
      let both = self.t.and(user, fatal);
      let one = self.t.not(both);
      if !self.t.is_open(one) {
        self.assumptions.push(one);
      }
      self.fail_if(fatal, true);
      self.fail_if(user, false);
      Some((u, x, user, fatal))
    } else {
      None
    };
    let failed = match failures {
      Some((.., user, fatal)) => self.t.or(user, fatal),
      None => self.t.fls(),
    };
    // Facts about an application under a quantifier would need the
    // quantifier; they only strengthen the encoding, so they are left out.
    for fact in facts_of(&mut self.t, native, &terms_of(args), &value, failed) {
      if !self.t.is_open(fact) {
        self.assumptions.push(fact);
      }
    }
    self.abstractions.push(super::Abstraction {
      native,
      args: args.to_vec(),
      result: value.clone(),
      fun: f,
      failures,
    });
    let _ = span;
    Some(Ok(value))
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
      Builtin::Keys | Builtin::Select | Builtin::SelectWithFields | Builtin::FoldDb => self.queries(span, native, args),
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
      Builtin::Pow => self.power(span, &args),
      Builtin::BitwiseAnd | Builtin::BitwiseOr | Builtin::BitwiseXor | Builtin::BitwiseFlip | Builtin::BitShift => {
        self.bitwise(span, native, &args)
      },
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

  /// `map`, `filter` and `fold` over a list of unknown length, exactly:
  /// pure bodies use `seq.map` / `seq.foldl`, while bodies with table writes,
  /// reads, guard/capability checks, or accumulator-dependent failures thread
  /// their state `(val, err, inv, tables...)` through a single `seq.foldl`.
  fn over_sequence(&mut self, span: &Span, native: Builtin, f: &Val, init: Option<Val>, list: &Val) -> R<Val> {
    let unknown = || format!("{} over a list of unknown length", native.name());
    let Val::List(elem, s) = list else {
      return stop(span, unknown());
    };
    let (elem, s) = (elem.clone(), *s);
    let Some(esort) = sort_of(&elem) else {
      return stop(span, unknown());
    };
    let x = self.t.bound(esort.clone());
    let xv = Val::of(&elem, x);

    // Prepare accumulator info for `fold` up front.
    let fold_acc = if matches!(native, Builtin::Map | Builtin::Filter) {
      None
    } else {
      let Some(init) = init else {
        return stop(span, unknown());
      };
      let (Some(ity), Some(it)) = (init.ty(), init.term()) else {
        return stop(span, format!("{} from a value of this type", unknown()));
      };
      let Some(isort) = sort_of(&ity) else {
        return stop(span, format!("{} from a value of this type", unknown()));
      };
      let acc = self.t.bound(isort.clone());
      Some((ity, isort, it, acc))
    };

    // Probe pass: run the body once to discover result type, failures, and written tables.
    let probe_acc = fold_acc.as_ref().map(|(ity, _, _, acc)| Val::of(ity, *acc));
    let (probe_val, user, fatal, written_tables) = self.lambda_probe(span, |me| match native {
      Builtin::Map => me.apply(span, f, vec![xv.clone()]),
      Builtin::Filter => {
        let r = me.apply(span, f, vec![xv.clone()])?;
        Ok(Val::Bool(me.bool_of(span, r)?))
      },
      _ => {
        let accv = probe_acc.unwrap_or(Val::Unit);
        me.apply(span, f, vec![accv, xv.clone()])
      },
    })?;

    let seq = SeqFold {
      span,
      native,
      f,
      elem: &elem,
      esort: &esort,
      s,
    };
    if !written_tables.is_empty() {
      return self.fold_with_db_state(
        seq,
        fold_acc.as_ref().map(|(ity, isort, it, _)| (ity, isort, *it)),
        &probe_val,
        &written_tables,
      );
    }

    match native {
      Builtin::Map => {
        let (Some(rty), Some(rt)) = (probe_val.ty(), super::value::pack(&mut self.t, &probe_val)) else {
          return stop(span, format!("{} to values of this type", unknown()));
        };
        if sort_of(&rty).is_none() {
          return stop(span, format!("{} to values of this type", unknown()));
        }
        let lam = self.t.lambda(&[x], rt);
        let out = self.t.seq_map(lam, s);
        self.sequence_failures(span, user, fatal, x, None, s)?;
        Ok(Val::List(rty, out))
      },
      Builtin::Filter => {
        let Val::Bool(keep) = probe_val else {
          return stop(span, unknown());
        };
        let acc = self.t.bound(Sort::Seq(Box::new(esort.clone())));
        let unit = self.t.seq_unit(x);
        let with = self.t.seq_concat(acc, unit);
        let body = self.t.ite(keep, with, acc);
        let lam = self.t.lambda(&[acc, x], body);
        let empty = self.t.empty_seq(esort);
        let out = self.t.seq_foldl(lam, empty, s);
        self.sequence_failures(span, user, fatal, x, None, s)?;
        Ok(Val::List(elem, out))
      },
      _ => {
        let Some((ity, isort, it, acc)) = fold_acc else {
          return stop(span, unknown());
        };
        let r = self.coerce(span, probe_val, &ity)?;
        let (Some(rty), Some(rt)) = (r.ty(), r.term()) else {
          return stop(span, format!("{} to values of this type", unknown()));
        };
        if rty != ity {
          return stop(span, format!("{} whose accumulator changes type", unknown()));
        }
        if self.t.mentions(user, acc) || self.t.mentions(fatal, acc) {
          return self.fold_with_error_state(seq, &ity, &isort, it);
        }
        let lam = self.t.lambda(&[acc, x], rt);
        let out = self.t.seq_foldl(lam, it, s);
        self.sequence_failures(span, user, fatal, x, Some(acc), s)?;
        Ok(Val::of(&ity, out))
      },
    }
  }

  /// Exact single-pass `seq.foldl` over `Rec(val, err)` when a `fold`'s
  /// failure condition depends on its accumulator.
  fn fold_with_error_state(&mut self, seq: SeqFold<'_>, ity: &Ty, isort: &Sort, init_term: TermId) -> R<Val> {
    let SeqFold {
      span,
      f,
      elem,
      esort,
      s,
      ..
    } = seq;
    let state_sort = Sort::Rec(vec![
      (kda_pact_value::Text::from("val"), isort.clone()),
      (kda_pact_value::Text::from("err"), Sort::Int),
    ]);
    let zero = self.t.small(0);
    let one = self.t.small(1);
    let two = self.t.small(2);
    let init_st = self.t.mk(state_sort.clone(), vec![init_term, zero]);
    let st_var = self.t.bound(state_sort.clone());
    let x = self.t.bound(esort.clone());
    let prev_val = self.t.field(st_var, 0);
    let prev_err = self.t.field(st_var, 1);

    let accv = Val::of(ity, prev_val);
    let xv = Val::of(elem, x);
    let (r, user, fatal, _) = self.lambda_probe(span, |me| me.apply(span, f, vec![accv, xv]))?;
    let r = self.coerce(span, r, ity)?;
    let Some(rt) = r.term() else {
      return stop(span, "fold over a list of unknown length to values of this type");
    };

    let ok_so_far = self.t.eq(prev_err, zero);
    let user_or_none = self.t.ite(user, one, zero);
    let step_err = self.t.ite(fatal, two, user_or_none);
    let step_ok_now = self.t.eq(step_err, zero);
    let step_ok = self.t.and(ok_so_far, step_ok_now);
    let next_err = self.t.ite(ok_so_far, step_err, prev_err);
    let next_val = self.t.ite(step_ok, rt, prev_val);
    let next_st = self.t.mk(state_sort, vec![next_val, next_err]);

    let lam = self.t.lambda(&[st_var, x], next_st);
    let final_st = self.t.seq_foldl(lam, init_st, s);
    let final_val = self.t.field(final_st, 0);
    let final_err = self.t.field(final_st, 1);
    let is_fatal = self.t.eq(final_err, two);
    self.fail_if(is_fatal, true);
    let is_user = self.t.eq(final_err, one);
    self.fail_if(is_user, false);
    Ok(Val::of(ity, final_val))
  }

  /// Exact single-pass `seq.foldl` threading `(val, err, inv, table_arrays...)`
  /// for `map`, `filter`, and `fold` bodies that write to tables.
  fn fold_with_db_state(
    &mut self,
    seq: SeqFold<'_>,
    fold_acc: Option<(&Ty, &Sort, TermId)>,
    probe_val: &Val,
    written_tables: &std::collections::BTreeSet<kda_pact_value::Text>,
  ) -> R<Val> {
    let SeqFold { span, native, s, .. } = seq;
    let (out_ty, val_sort, init_val) = self.db_fold_init(seq, fold_acc, probe_val)?;
    let tables = self.loop_tables(span, written_tables)?;

    let zero = self.t.small(0);
    let one = self.t.small(1);
    let two = self.t.small(2);
    let tru = self.t.tru();

    let state_sort = self.db_fold_sort(val_sort, &tables);
    let mut init_terms: Vec<TermId> = vec![init_val, zero, tru];
    for table in &tables {
      init_terms.push(table.before.exists);
      init_terms.extend(table.cols.iter().map(|col| table.before.cols[col]));
    }
    let init_st = self.t.mk(state_sort.clone(), init_terms);
    let st_var = self.t.bound(state_sort.clone());
    let x = self.t.bound(seq.esort.clone());
    let prev_val = self.t.field(st_var, 0);
    let prev_err = self.t.field(st_var, 1);
    let prev_inv = self.t.field(st_var, 2);

    let step = self.db_fold_step(seq, &out_ty, prev_val, st_var, x, &tables)?;

    let ok_so_far = self.t.eq(prev_err, zero);
    let user_or_none = self.t.ite(step.user, one, zero);
    let step_err = self.t.ite(step.fatal, two, user_or_none);
    let step_ok_now = self.t.eq(step_err, zero);
    let step_ok = self.t.and(ok_so_far, step_ok_now);
    let next_err = self.t.ite(ok_so_far, step_err, prev_err);

    let next_val = self.db_fold_next_val(seq, &out_ty, step.val, prev_val, step_ok, x)?;

    let inv_terms: Vec<TermId> = step.invs.into_iter().map(|(_, _, g)| g).collect();
    let step_inv = self.t.and_all(&inv_terms);
    let inv_mentions_st = self.t.mentions(step_inv, st_var);
    let inv_mentions_x = self.t.mentions(step_inv, x);
    let both_inv = self.t.and(prev_inv, step_inv);
    let next_inv = self.t.ite(step_ok, both_inv, prev_inv);

    let mut next_fields = vec![next_val, next_err, next_inv];
    for (table, ((prev_ex, prev_cols), upd)) in tables.iter().zip(step.prev.iter().zip(step.updated.iter())) {
      next_fields.push(self.t.ite(step_ok, upd.exists, *prev_ex));
      for (col, prev_c) in table.cols.iter().zip(prev_cols.iter()) {
        let upd_c = upd.cols[col];
        next_fields.push(self.t.ite(step_ok, upd_c, *prev_c));
      }
    }

    let next_st = self.t.mk(state_sort, next_fields);
    let lam = self.t.lambda(&[st_var, x], next_st);
    let final_st = self.t.seq_foldl(lam, init_st, s);
    let final_val = self.t.field(final_st, 0);
    let final_err = self.t.field(final_st, 1);
    let final_inv = self.t.field(final_st, 2);

    // When `step_inv` does not depend on the fold state `st_var`, checking it
    // directly over `s` is logically equivalent on every succeeding execution
    // and avoids forcing the solver to synthesize a `seq.foldl` invariant.
    let loop_inv = if inv_mentions_st {
      final_inv
    } else if inv_mentions_x {
      let in_s = self.t.seq_contains(s, x);
      let body = self.t.implies(in_s, step_inv);
      self.t.quant(true, &[x], body)
    } else {
      let len = self.t.seq_len(s);
      let non_empty = self.t.lt(zero, len);
      self.t.implies(non_empty, step_inv)
    };

    self.store_fold_tables(final_st, &tables, loop_inv);

    let is_fatal = self.t.eq(final_err, two);
    self.fail_if(is_fatal, true);
    let is_user = self.t.eq(final_err, one);
    self.fail_if(is_user, false);

    Ok(match native {
      Builtin::Map | Builtin::Filter => {
        if let Ty::List(inner) = out_ty {
          Val::List(*inner, final_val)
        } else {
          Val::of(&out_ty, final_val)
        }
      },
      _ => Val::of(&out_ty, final_val),
    })
  }

  /// The fold state's value: its type, its sort, and its initial term.
  fn db_fold_init(
    &mut self,
    seq: SeqFold<'_>,
    fold_acc: Option<(&Ty, &Sort, TermId)>,
    probe_val: &Val,
  ) -> R<(Ty, Sort, TermId)> {
    let SeqFold {
      span,
      native,
      elem,
      esort,
      ..
    } = seq;
    Ok(match native {
      Builtin::Map => {
        let Some(rty) = probe_val.ty() else {
          return stop(span, "map over a list of unknown length to values of this type");
        };
        let Some(rsort) = sort_of(&rty) else {
          return stop(span, "map over a list of unknown length to values of this type");
        };
        let empty = self.t.empty_seq(rsort.clone());
        (Ty::List(Box::new(rty)), Sort::Seq(Box::new(rsort)), empty)
      },
      Builtin::Filter => {
        let empty = self.t.empty_seq(esort.clone());
        (
          Ty::List(Box::new(elem.clone())),
          Sort::Seq(Box::new(esort.clone())),
          empty,
        )
      },
      _ => {
        let Some((ity, isort, it)) = fold_acc else {
          return stop(span, "fold over a list of unknown length");
        };
        (ity.clone(), isort.clone(), it)
      },
    })
  }

  /// Snapshots the initial state of every table written in the loop.
  fn loop_tables(
    &self,
    span: &Span,
    written_tables: &std::collections::BTreeSet<kda_pact_value::Text>,
  ) -> R<Vec<LoopTable>> {
    let mut tables = Vec::new();
    for tkey in written_tables {
      let Some(before) = self.st.db.get(tkey).cloned() else {
        return stop(span, format!("table {tkey} state unavailable inside loop"));
      };
      tables.push(LoopTable {
        key: tkey.clone(),
        cols: before.cols.keys().cloned().collect(),
        before,
      });
    }
    Ok(tables)
  }

  /// The record sort of the fold state: `val`, `err`, `inv`, then each
  /// table's `exists` array and column arrays.
  fn db_fold_sort(&self, val_sort: Sort, tables: &[LoopTable]) -> Sort {
    let mut rec_fields: Vec<(kda_pact_value::Text, Sort)> = vec![
      (kda_pact_value::Text::from("val"), val_sort),
      (kda_pact_value::Text::from("err"), Sort::Int),
      (kda_pact_value::Text::from("inv"), Sort::Bool),
    ];
    for (ti, table) in tables.iter().enumerate() {
      rec_fields.push((
        kda_pact_value::Text::from(format!("t{ti}_ex")),
        self.t.sort(table.before.exists).clone(),
      ));
      for (ci, col) in table.cols.iter().enumerate() {
        rec_fields.push((
          kda_pact_value::Text::from(format!("t{ti}_c{ci}")),
          self.t.sort(table.before.cols[col]).clone(),
        ));
      }
    }
    Sort::Rec(rec_fields)
  }

  /// Runs the body once over the bound state `st_var` and element `x`,
  /// with the tables unpacked from the state, and restores the outer state.
  fn db_fold_step(
    &mut self,
    seq: SeqFold<'_>,
    out_ty: &Ty,
    prev_val: TermId,
    st_var: TermId,
    x: TermId,
    tables: &[LoopTable],
  ) -> R<DbFoldStep> {
    let SeqFold {
      span, native, f, elem, ..
    } = seq;
    let db_before = self.st.db.clone();
    let mut field_idx = 3;
    let mut prev = Vec::with_capacity(tables.len());
    for table in tables {
      let ex_term = self.t.field(st_var, field_idx);
      field_idx += 1;
      let mut cols = std::collections::BTreeMap::new();
      let mut col_terms = Vec::with_capacity(table.cols.len());
      for col in &table.cols {
        let c_term = self.t.field(st_var, field_idx);
        field_idx += 1;
        cols.insert(col.clone(), c_term);
        col_terms.push(c_term);
      }
      prev.push((ex_term, col_terms));
      self
        .st
        .db
        .insert(table.key.clone(), super::TableState { cols, exists: ex_term });
    }

    let prev_writes = std::mem::take(&mut self.lambda_writes);
    let prev_invs = std::mem::take(&mut self.lambda_inv_goals);
    let events_len = self.events.len();
    let saved = (self.st.path, self.st.ok, self.st.user, self.st.fatal);
    let tru = self.t.tru();
    let fls = self.t.fls();
    (self.st.path, self.st.ok, self.st.user, self.st.fatal) = (tru, tru, fls, fls);
    self.in_lambda += 1;

    let xv = Val::of(elem, x);
    let step_res = match native {
      Builtin::Map => self.apply(span, f, vec![xv]),
      Builtin::Filter => {
        let r = self.apply(span, f, vec![xv]);
        r.and_then(|v| Ok(Val::Bool(self.bool_of(span, v)?)))
      },
      _ => {
        let accv = Val::of(out_ty, prev_val);
        self.apply(span, f, vec![accv, xv])
      },
    };

    let (user, fatal) = (self.st.user, self.st.fatal);
    self.in_lambda -= 1;
    (self.st.path, self.st.ok, self.st.user, self.st.fatal) = saved;
    self.events.truncate(events_len);
    let invs = std::mem::replace(&mut self.lambda_inv_goals, prev_invs);
    self.lambda_writes = prev_writes;

    let updated = tables
      .iter()
      .map(|t| self.st.db.get(&t.key).cloned().unwrap_or_else(|| t.before.clone()))
      .collect();
    self.st.db = db_before;
    Ok(DbFoldStep {
      val: step_res?,
      user,
      fatal,
      invs,
      updated,
      prev,
    })
  }

  /// The fold state's next value after a step that produced `step_val`.
  fn db_fold_next_val(
    &mut self,
    seq: SeqFold<'_>,
    out_ty: &Ty,
    step_val: Val,
    prev_val: TermId,
    step_ok: TermId,
    x: TermId,
  ) -> R<TermId> {
    let SeqFold { span, native, .. } = seq;
    Ok(match native {
      Builtin::Map => {
        let Some(rt) = super::value::pack(&mut self.t, &step_val) else {
          return stop(span, "map over a list of unknown length to values of this type");
        };
        let unit = self.t.seq_unit(rt);
        let with = self.t.seq_concat(prev_val, unit);
        self.t.ite(step_ok, with, prev_val)
      },
      Builtin::Filter => {
        let Val::Bool(keep) = step_val else {
          return stop(span, "filter over a list of unknown length");
        };
        let unit = self.t.seq_unit(x);
        let with = self.t.seq_concat(prev_val, unit);
        let do_keep = self.t.and(step_ok, keep);
        self.t.ite(do_keep, with, prev_val)
      },
      _ => {
        let coerced = self.coerce(span, step_val, out_ty)?;
        let Some(rt) = coerced.term() else {
          return stop(span, "fold over a list of unknown length to values of this type");
        };
        self.t.ite(step_ok, rt, prev_val)
      },
    })
  }

  /// Writes the fold's final table arrays back, guarded by the path, and
  /// records `loop_inv` against each table's invariants.
  fn store_fold_tables(&mut self, final_st: TermId, tables: &[LoopTable], loop_inv: TermId) {
    let outer_g = self.guard();
    let mut out_idx = 3;
    for table in tables {
      let fin_ex = self.t.field(final_st, out_idx);
      out_idx += 1;
      let exists = self.t.ite(outer_g, fin_ex, table.before.exists);
      let mut cols = std::collections::BTreeMap::new();
      for col in &table.cols {
        let fin_c = self.t.field(final_st, out_idx);
        out_idx += 1;
        cols.insert(col.clone(), self.t.ite(outer_g, fin_c, table.before.cols[col]));
      }
      self.st.db.insert(table.key.clone(), super::TableState { cols, exists });
      if self.in_lambda > 0 {
        self.lambda_writes.insert(table.key.clone());
      }
      if let Some(invs) = self.invariants.get(&table.key) {
        let goal = self.t.implies(outer_g, loop_inv);
        for i in 0..invs.len() {
          if self.in_lambda > 0 {
            self.lambda_inv_goals.push((table.key.clone(), i, goal));
          } else {
            self.inv_goals.entry((table.key.clone(), i)).or_default().push(goal);
          }
        }
      }
    }
  }

  /// Probes a lambda body over bound variables, permitting table reads,
  /// table writes (tracked in the returned table set), and guard/cap checks,
  /// while rejecting unsupported state mutations (managed cap updates,
  /// unknown module-ref calls, open assumptions).
  fn lambda_probe(
    &mut self,
    span: &Span,
    f: impl FnOnce(&mut Self) -> R<Val>,
  ) -> R<(Val, TermId, TermId, std::collections::BTreeSet<kda_pact_value::Text>)> {
    let counts = |me: &Self| {
      let i = &me.inputs;
      [
        me.st.managed.len(),
        me.st.grants.len(),
        me.st.unknown_calls.len(),
        i.msg.len(),
        i.installed.len(),
        i.guard_texts.len(),
      ]
    };
    let before = counts(self);
    let (events, assumptions) = (self.events.len(), self.assumptions.len());
    let db_before = self.st.db.clone();
    let prev_writes = std::mem::take(&mut self.lambda_writes);
    let prev_invs = std::mem::take(&mut self.lambda_inv_goals);
    let saved = (self.st.path, self.st.ok, self.st.user, self.st.fatal);
    let (tru, fls) = (self.t.tru(), self.t.fls());
    (self.st.path, self.st.ok, self.st.user, self.st.fatal) = (tru, tru, fls, fls);
    self.in_lambda += 1;
    let r = f(self);
    let (user, fatal) = (self.st.user, self.st.fatal);
    self.in_lambda -= 1;
    (self.st.path, self.st.ok, self.st.user, self.st.fatal) = saved;
    self.events.truncate(events);
    let written = std::mem::replace(&mut self.lambda_writes, prev_writes);
    self.lambda_inv_goals = prev_invs;

    // Restore pre-probe db while preserving initial TableState entries for tables
    // first created during the probe (so `inputs.tables` and `st.db` stay aligned).
    let mut restored_db = db_before;
    if let Some(initial_tables) = self.inputs.tables.get(self.tx) {
      for (tkey, (init_state, _)) in initial_tables {
        restored_db.entry(tkey.clone()).or_insert_with(|| init_state.clone());
      }
    }
    self.st.db = restored_db;

    let v = r?;
    let open_facts = self.assumptions[assumptions..].iter().any(|a| self.t.is_open(*a));
    if counts(self) != before || open_facts {
      return stop(
        span,
        "a function over a list of unknown length that mutates managed capabilities or reads message data",
      );
    }
    Ok((v, user, fatal, written))
  }

  /// Evaluates `f` as a pure query/consumer over bound variables (`select`/`fold-db`).
  fn effect_free(&mut self, span: &Span, f: impl FnOnce(&mut Self) -> R<Val>) -> R<(Val, TermId, TermId)> {
    let (v, user, fatal, written) = self.lambda_probe(span, f)?;
    if !written.is_empty() {
      return stop(span, "a table query that writes to a table");
    }
    Ok((v, user, fatal))
  }

  /// The failure of the first element whose function fails, over a list
  /// of unknown length; the failure may not depend on a fold's
  /// accumulator.
  fn sequence_failures(
    &mut self,
    span: &Span,
    user: TermId,
    fatal: TermId,
    x: TermId,
    acc: Option<TermId>,
    s: TermId,
  ) -> R<()> {
    if self.t.as_bool(user) == Some(false) && self.t.as_bool(fatal) == Some(false) {
      return Ok(());
    }
    if let Some(a) = acc
      && (self.t.mentions(user, a) || self.t.mentions(fatal, a))
    {
      return stop(
        span,
        "a fold over a list of unknown length that fails depending on its accumulator",
      );
    }
    let (zero, one, two) = (self.t.small(0), self.t.small(1), self.t.small(2));
    let k = self.t.bound(Sort::Int);
    let failed = self.t.eq(k, zero);
    let so_far = self.t.not(failed);
    let user_or_none = self.t.ite(user, one, zero);
    let this = self.t.ite(fatal, two, user_or_none);
    let body = self.t.ite(so_far, k, this);
    let lam = self.t.lambda(&[k, x], body);
    let kind = self.t.seq_foldl(lam, zero, s);
    let is_fatal = self.t.eq(kind, two);
    self.fail_if(is_fatal, true);
    let is_user = self.t.eq(kind, one);
    self.fail_if(is_user, false);
    Ok(())
  }

  /// `filter` of a list whose length is known: the elements whose
  /// predicate holds, decided element by element where the predicate is
  /// known and as a conditional sequence where it is not.
  fn filter(&mut self, span: &Span, pred: &Val, list: &Val, items: Vec<Val>) -> R<Val> {
    let elem = match list {
      Val::List(e, _) => Some(e.clone()),
      _ => items.first().and_then(Val::ty),
    };
    let mut known = Vec::new();
    let mut acc: Option<TermId> = None;
    for i in items {
      let kept = self.apply(span, pred, vec![i.clone()])?;
      let keep = self.bool_of(span, kept)?;
      if acc.is_none() && self.t.as_bool(keep).is_some() {
        if self.t.as_bool(keep) == Some(true) {
          known.push(i);
        }
        continue;
      }
      let (Some(elem), Some(x)) = (elem.as_ref(), i.term()) else {
        return stop(
          span,
          "filter of a list of this type whose predicate is not known statically",
        );
      };
      let Some(sort) = sort_of(elem) else {
        return stop(
          span,
          "filter of a list of this type whose predicate is not known statically",
        );
      };
      let so_far = if let Some(a) = acc {
        a
      } else {
        let ts: Vec<TermId> = known.iter().filter_map(Val::term).collect();
        self.t.seq_of(sort, &ts)
      };
      let unit = self.t.seq_unit(x);
      let with = self.t.seq_concat(so_far, unit);
      acc = Some(self.t.ite(keep, with, so_far));
    }
    if let (Some(a), Some(e)) = (acc, elem.clone()) {
      return Ok(Val::List(e, a));
    }
    if known.is_empty()
      && let Some(e) = elem
      && let Some(sort) = sort_of(&e)
    {
      return Ok(Val::List(e, self.t.empty_seq(sort)));
    }
    Ok(self.list(known))
  }

  /// Bitwise natives on integers as Pact computes them (two's complement
  /// of unbounded width), exactly where one operand is known: each bit of
  /// a mask is a floor division and a remainder by a power of two.
  fn bitwise(&mut self, span: &Span, native: Builtin, args: &[Val]) -> R<Val> {
    const WIDTH: u64 = 512;
    let ints: Option<Vec<TermId>> = args
      .iter()
      .map(|a| match a {
        Val::Int(t) => Some(*t),
        _ => None,
      })
      .collect();
    let Some(ints) = ints else {
      return Ok(self.type_error());
    };
    let known = |t: &Self, x: TermId| t.t.as_int(x).filter(|i| i.bits() <= WIDTH).cloned();
    let r = match (native, ints.as_slice()) {
      (Builtin::BitwiseFlip, [x]) => flip(&mut self.t, *x),
      (Builtin::BitShift, [x, n]) => {
        let Some(n) = known(self, *n)
          .and_then(|n| n.to_i64())
          .filter(|n| n.unsigned_abs() <= WIDTH)
        else {
          return stop(span, "`shift` by an amount not known statically");
        };
        let f = self
          .t
          .int(Integer::from(2).pow(u32::try_from(n.unsigned_abs()).unwrap_or(0)));
        if n >= 0 {
          self.t.mul(*x, f)
        } else {
          self.t.floor_div(*x, f)
        }
      },
      (_, [a, b]) => {
        let (x, c) = match (known(self, *a), known(self, *b)) {
          (_, Some(c)) => (*a, c),
          (Some(c), None) => (*b, c),
          (None, None) => return stop(span, format!("`{}` of values not known statically", native.name())),
        };
        mask(&mut self.t, native, x, &c)
      },
      _ => return Ok(self.type_error()),
    };
    Ok(Val::Int(r))
  }

  /// An integer to a small known power, as repeated multiplication.
  fn power(&mut self, span: &Span, args: &[Val]) -> R<Val> {
    if let [Val::Int(x), Val::Int(n)] = args
      && let Some(n) = self
        .t
        .as_int(*n)
        .and_then(Integer::to_i64)
        .filter(|n| (0..=16).contains(n))
    {
      let mut acc = self.t.small(1);
      for _ in 0..n {
        acc = self.t.mul(acc, *x);
      }
      return Ok(Val::Int(acc));
    }
    stop(span, "`^`")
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
        let byte = self.t.small(256);
        let places = self.t.floor_mod(p, byte);
        match arith::dec_round_to(&mut self.t, x, places, rounding(native)) {
          Some(r) => Ok(Val::Dec(r)),
          None => Ok(Val::Dec(arith::dec_round_to_any(
            &mut self.t,
            x,
            places,
            rounding(native),
          ))),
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
            match super::value::pack(&mut self.t, &x) {
              Some(x) if x_ty_matches(x, &e, &self.t) => Val::Bool(self.t.seq_contains(s, x)),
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
          return self.over_sequence(span, native, &f, None, &l);
        };
        if native == Builtin::Filter {
          return self.filter(span, &f, &l, items);
        }
        let mut out = Vec::new();
        for i in items {
          out.push(self.apply(span, &f, vec![i])?);
        }
        Ok(self.list(out))
      },
      Builtin::Fold => {
        let (f, init, l) = (arg(), arg(), arg());
        let Some(items) = self.elems(&l) else {
          return self.over_sequence(span, native, &f, Some(init), &l);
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
        Val::Str(name) => Ok(self.enforce_keyset_name(span, name)),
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

  /// `keys`, `select` and `fold-db`: the table's keys as a sequence, the
  /// rows at them filtered and mapped by lambdas over a bound key.
  fn queries(&mut self, span: &Span, native: Builtin, args: Vec<Val>) -> R<Val> {
    let mut it = args.into_iter();
    let Some(Val::Table(table)) = it.next() else {
      return Ok(self.type_error());
    };
    let keys = self.keys(span, &table)?;
    if native == Builtin::Keys {
      return Ok(Val::List(Ty::Str, keys));
    }
    let rest: Vec<Val> = it.collect();
    let (fields, query, consumer) = match (native, rest.as_slice()) {
      (Builtin::Select, [q]) => (None, q.clone(), None),
      (Builtin::SelectWithFields, [fs, q]) => {
        let Some(items) = self.elems(fs) else {
          return stop(span, "select of fields not known statically");
        };
        let mut names = Vec::new();
        for i in items {
          let t = self.str_term(span, i)?;
          match self.t.as_str(t) {
            Some(n) => names.push(Text::from(n)),
            None => return stop(span, "select of fields not known statically"),
          }
        }
        (Some(names), q.clone(), None)
      },
      (Builtin::FoldDb, [q, c]) => (None, q.clone(), Some(c.clone())),
      _ => return Ok(self.type_error()),
    };
    let k = self.t.bound(Sort::Str);
    let key = Val::Str(k);
    let (keep, user, fatal) = self.effect_free(span, |me| {
      let row = me.listed_row(span, &table, k)?;
      let args = if native == Builtin::FoldDb {
        vec![key.clone(), row]
      } else {
        vec![row]
      };
      let r = me.apply(span, &query, args)?;
      Ok(Val::Bool(me.bool_of(span, r)?))
    })?;
    let Val::Bool(keep) = keep else {
      return stop(span, "a query of this type");
    };
    self.sequence_failures(span, user, fatal, k, None, keys)?;
    let acc = self.t.bound(Sort::Seq(Box::new(Sort::Str)));
    let unit = self.t.seq_unit(k);
    let with = self.t.seq_concat(acc, unit);
    let body = self.t.ite(keep, with, acc);
    let lam = self.t.lambda(&[acc, k], body);
    let empty = self.t.empty_seq(Sort::Str);
    let matched = self.t.seq_foldl(lam, empty, keys);
    let (value, user, fatal) = self.effect_free(span, |me| {
      let row = me.listed_row(span, &table, k)?;
      match &consumer {
        Some(c) => me.apply(span, c, vec![key.clone(), row]),
        None => Ok(match (&fields, row) {
          (Some(fs), Val::Obj(r)) => Val::Obj(r.into_iter().filter(|(n, _)| fs.contains(n)).collect()),
          (_, row) => row,
        }),
      }
    })?;
    self.sequence_failures(span, user, fatal, k, None, matched)?;
    let (Some(ty), Some(term)) = (value.ty(), super::value::pack(&mut self.t, &value)) else {
      return stop(span, "fold-db to values of this type");
    };
    let lam = self.t.lambda(&[k], term);
    Ok(Val::List(ty, self.t.seq_map(lam, matched)))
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
          Some(Ty::ModRef(_)) | None => return stop(span, "typeof of this value"),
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

/// Whether a packed value has the sort of a list's elements.
fn x_ty_matches(x: TermId, elem: &Ty, t: &crate::smt::Terms) -> bool {
  sort_of(elem).as_ref() == Some(t.sort(x))
}

fn flip(t: &mut crate::smt::Terms, x: TermId) -> TermId {
  let n = t.neg(x);
  let one = t.small(1);
  t.sub(n, one)
}

/// Bit `b` of `x`, 0 or 1.
fn bit(t: &mut crate::smt::Terms, x: TermId, b: u32) -> TermId {
  let power = t.int(Integer::from(2).pow(b));
  let shifted = t.floor_div(x, power);
  let two = t.small(2);
  t.floor_mod(shifted, two)
}

/// `&`, `|` or `xor` of `x` with the known `c`.
fn mask(t: &mut crate::smt::Terms, native: Builtin, x: TermId, c: &Integer) -> TermId {
  if c.signum() < 0 {
    // With `~c` non-negative: `x & c = x - (x & ~c)`,
    // `x | c = ~(~x & ~c)`, `x xor c = ~(x xor ~c)`.
    let nc = c.bit_not();
    return match native {
      Builtin::BitwiseAnd => {
        let m = mask(t, Builtin::BitwiseAnd, x, &nc);
        t.sub(x, m)
      },
      Builtin::BitwiseOr => {
        let nx = flip(t, x);
        let m = mask(t, Builtin::BitwiseAnd, nx, &nc);
        flip(t, m)
      },
      _ => {
        let m = mask(t, Builtin::BitwiseXor, x, &nc);
        flip(t, m)
      },
    };
  }
  let mut acc = match native {
    Builtin::BitwiseAnd => t.small(0),
    _ => x,
  };
  let bits = u32::try_from(c.bits()).unwrap_or(0);
  for b in 0..bits {
    let p = Integer::from(2).pow(b);
    if p.bit_and(c).is_zero() {
      continue;
    }
    let xb = bit(t, x, b);
    let pw = t.int(p);
    let term = match native {
      Builtin::BitwiseAnd => t.mul(xb, pw),
      Builtin::BitwiseOr => {
        let one = t.small(1);
        let unset = t.sub(one, xb);
        t.mul(unset, pw)
      },
      _ => {
        let one = t.small(1);
        let two = t.small(2);
        let twice = t.mul(two, xb);
        let sign = t.sub(one, twice);
        t.mul(sign, pw)
      },
    };
    acc = t.add(acc, term);
  }
  acc
}

fn terms_of(args: &[Val]) -> Vec<TermId> {
  args.iter().filter_map(Val::term).collect()
}

/// Natives that fail on no arguments of the types the encoding abstracts
/// them at.
fn never_fails(native: Builtin) -> bool {
  matches!(
    native,
    Builtin::BitwiseAnd | Builtin::BitwiseOr | Builtin::BitwiseXor | Builtin::BitwiseFlip | Builtin::Reverse
  )
}

/// What is known of an abstracted native's result whatever its arguments,
/// for the solver to use before the VM's values: each holds of the VM's
/// native wherever it succeeds.
fn facts_of(
  terms: &mut crate::smt::Terms,
  native: Builtin,
  args: &[TermId],
  value: &Val,
  failed: TermId,
) -> Vec<TermId> {
  let ok = terms.not(failed);
  let zero = terms.small(0);
  let one = terms.small(1);
  let mut holds = Vec::new();
  let mut always = Vec::new();
  match (native, args, value) {
    (Builtin::Exp, _, Val::Dec(r)) => holds.push(terms.ge(*r, zero)),
    (Builtin::Sqrt, [x], Val::Dec(r)) => {
      holds.push(terms.ge(*r, zero));
      let bad = terms.lt(*x, zero);
      always.push(terms.implies(bad, failed));
    },
    (Builtin::Ln, [x], _) => {
      let bad = terms.le(*x, zero);
      always.push(terms.implies(bad, failed));
    },
    (Builtin::Pow, [x, y], Val::Int(r)) => {
      let neg = terms.lt(*y, zero);
      always.push(terms.implies(neg, failed));
      let y0 = terms.eq(*y, zero);
      let r1 = terms.eq(*r, one);
      holds.push(terms.implies(y0, r1));
      let y1 = terms.eq(*y, one);
      let rx = terms.eq(*r, *x);
      holds.push(terms.implies(y1, rx));
      let x0 = terms.eq(*x, zero);
      let ypos = terms.gt(*y, zero);
      let both = terms.and(x0, ypos);
      let r0 = terms.eq(*r, zero);
      holds.push(terms.implies(both, r0));
      let x1 = terms.eq(*x, one);
      let ynn = terms.ge(*y, zero);
      let one_case = terms.and(x1, ynn);
      holds.push(terms.implies(one_case, r1));
      let xnn = terms.ge(*x, zero);
      let rnn = terms.ge(*r, zero);
      holds.push(terms.implies(xnn, rnn));
    },
    (Builtin::Pow, [x, _], Val::Dec(r)) => {
      let xnn = terms.ge(*x, zero);
      let rnn = terms.ge(*r, zero);
      holds.push(terms.implies(xnn, rnn));
    },
    (Builtin::BitwiseAnd, [x, y], Val::Int(r)) => {
      let xnn = terms.ge(*x, zero);
      let ynn = terms.ge(*y, zero);
      let either = terms.or(xnn, ynn);
      let rnn = terms.ge(*r, zero);
      holds.push(terms.implies(either, rnn));
      let below_x = terms.le(*r, *x);
      holds.push(terms.implies(xnn, below_x));
      let below_y = terms.le(*r, *y);
      holds.push(terms.implies(ynn, below_y));
    },
    (Builtin::Sort | Builtin::Reverse, [list], Val::List(_, out)) => {
      let before = terms.seq_len(*list);
      let after = terms.seq_len(*out);
      holds.push(terms.eq(before, after));
    },
    (Builtin::Distinct, [list], Val::List(_, out)) => {
      let before = terms.seq_len(*list);
      let after = terms.seq_len(*out);
      holds.push(terms.le(after, before));
      let empty = terms.eq(before, zero);
      let none = terms.eq(after, zero);
      holds.push(terms.eq(empty, none));
    },
    (Builtin::HashPoseidon | Builtin::PoseidonHashHackachain, [list], Val::Int(r)) => {
      let len = terms.seq_len(*list);
      let empty = terms.eq(len, zero);
      let eight = terms.small(8);
      let too_many = terms.gt(len, eight);
      let bad = terms.or(empty, too_many);
      always.push(terms.eq(bad, failed));
      holds.push(terms.ge(*r, zero));
    },
    _ => {},
  }
  always.extend(holds.into_iter().map(|h| terms.implies(ok, h)));
  always
}

/// The result type of a native the encoding abstracts, for arguments of
/// these types, and whether it can fail.
fn abstract_result(native: Builtin, args: &[Ty]) -> Option<(Ty, bool)> {
  let ints = args.iter().all(|t| *t == Ty::Int);
  let numbers = args.iter().all(|t| matches!(t, Ty::Int | Ty::Dec));
  Some(match (native, args) {
    (Builtin::Hash | Builtin::HashKeccak256, [_]) | (Builtin::TypeOfPrincipal, [Ty::Str]) => (Ty::Str, false),
    (Builtin::HashPoseidon | Builtin::PoseidonHashHackachain, [Ty::List(e)]) if **e == Ty::Int => (Ty::Int, true),
    (Builtin::IsPrincipal, [Ty::Str]) => (Ty::Bool, false),
    (Builtin::Pow | Builtin::LogBase, [_, _]) if numbers => (if ints { Ty::Int } else { Ty::Dec }, true),
    (Builtin::Exp | Builtin::Ln | Builtin::Sqrt, [Ty::Int | Ty::Dec])
    | (Builtin::RoundPrec | Builtin::CeilingPrec | Builtin::FloorPrec, [Ty::Dec, Ty::Int]) => (Ty::Dec, true),
    (Builtin::BitwiseAnd | Builtin::BitwiseOr | Builtin::BitwiseXor | Builtin::BitShift, [Ty::Int, Ty::Int])
    | (Builtin::BitwiseFlip, [Ty::Int])
    | (Builtin::StrToIntBase, [Ty::Int, Ty::Str]) => (Ty::Int, true),
    (Builtin::IntToStr, [Ty::Int, Ty::Int])
    | (Builtin::FormatTime, [Ty::Str, Ty::Time])
    | (Builtin::Format, [Ty::Str, Ty::List(_)]) => (Ty::Str, true),
    (Builtin::Sort | Builtin::Distinct | Builtin::Reverse, [t @ Ty::List(e)]) if !matches!(**e, Ty::Obj(_)) => {
      (t.clone(), true)
    },
    _ => return None,
  })
}

fn rounding(b: Builtin) -> Rounding {
  match b {
    Builtin::Round | Builtin::RoundPrec => Rounding::Round,
    Builtin::Ceiling | Builtin::CeilingPrec => Rounding::Ceiling,
    _ => Rounding::Floor,
  }
}

/// A `map`, `filter` or `fold` over a list of unknown length: the function
/// applied, the list's element type and sort, and its sequence term.
#[derive(Clone, Copy)]
struct SeqFold<'v> {
  span: &'v Span,
  native: Builtin,
  f: &'v Val,
  elem: &'v Ty,
  esort: &'v Sort,
  s: TermId,
}

/// A table a fold body writes, with its state before the fold.
struct LoopTable {
  key: Text,
  cols: Vec<Text>,
  before: super::TableState,
}

/// One symbolic run of a fold body: its value, failure conditions,
/// invariant goals, the tables it left, and the state terms it read them from.
struct DbFoldStep {
  val: Val,
  user: TermId,
  fatal: TermId,
  invs: Vec<(Text, usize, TermId)>,
  updated: Vec<super::TableState>,
  prev: Vec<(TermId, Vec<TermId>)>,
}

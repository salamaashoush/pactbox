//! Expressions: bidirectional inference. A context that knows the type it
//! wants checks its subexpressions against it, so a mismatch is reported
//! at the innermost expression that causes it; otherwise the type is
//! inferred and unified with what the context needs.

use std::collections::{BTreeMap, BTreeSet};

use kda_pact_ir::{Arg, Body, Builtin, Expr, ExprId, Form, Literal, Name, NameKind, Span};
use kda_pact_value::{Text, Type};

use crate::Checker;
use crate::ty::{Class, Constraint, ModRef, Printer, Row, Tv, Ty};

/// Where in a defpact an expression is: the step, and per step the row
/// variable of the object it yields.
#[derive(Clone, Debug)]
pub(crate) struct PactCx {
  pub(crate) step: usize,
  pub(crate) yields: Vec<Tv>,
}

pub(crate) struct Cx<'a> {
  pub(crate) body: &'a Body,
  /// Innermost last, as de Bruijn indices count from the end.
  pub(crate) locals: Vec<Ty>,
  pub(crate) pact: Option<PactCx>,
}

impl Cx<'_> {
  pub(crate) fn span(&self, id: ExprId) -> Span {
    self.body.span(id).clone()
  }

  fn local(&self, index: u32) -> Ty {
    let index = index as usize;
    match self.locals.len().checked_sub(index + 1) {
      Some(i) => self.locals[i].clone(),
      None => Ty::Dyn,
    }
  }

  /// A local whose run-time type `test` examines, as in
  /// `(= (typeof x) "decimal")`: the branches it guards may use it at
  /// different types, so within them it is `*`. Returns what to restore.
  fn forget_tested(&mut self, test: ExprId) -> Option<(usize, Ty)> {
    let typeof_local = |id: ExprId| match self.body.expr(id) {
      Expr::App { func, args } if matches!(self.body.expr(*func), Expr::Builtin(Builtin::TypeOf)) => {
        match args.as_slice() {
          [arg] => match self.body.expr(*arg) {
            Expr::Var(Name {
              kind: NameKind::Bound(i),
              ..
            }) => Some(*i as usize),
            _ => None,
          },
          _ => None,
        }
      },
      _ => None,
    };
    let Expr::App { func, args } = self.body.expr(test) else {
      return None;
    };
    if !matches!(self.body.expr(*func), Expr::Builtin(Builtin::Eq | Builtin::Neq)) {
      return None;
    }
    let index = args.iter().find_map(|&a| typeof_local(a))?;
    let slot = self.locals.len().checked_sub(index + 1)?;
    let old = std::mem::replace(&mut self.locals[slot], Ty::Dyn);
    Some((slot, old))
  }

  fn restore(&mut self, saved: Option<(usize, Ty)>) {
    if let Some((slot, ty)) = saved {
      self.locals[slot] = ty;
    }
  }

  pub(crate) fn string_literal(&self, id: ExprId) -> Option<Text> {
    match self.body.expr(id) {
      Expr::Const(Literal::String(s)) => Some(s.clone()),
      _ => None,
    }
  }
}

/// Lowering's stand-in for a non-binary `and`, `or` or `enforce`.
fn is_condition_lambda(params: &[Arg]) -> bool {
  params.first().is_some_and(|a| &*a.name == "#condArg1")
}

/// Whether the arguments misuse the form: `(and)` and `(and a)` are a
/// function and its partial application, as `fold` takes them.
fn misapplied(form: &Expr, args: &[ExprId]) -> bool {
  match form {
    Expr::Form(Form::And(..) | Form::Or(..)) => args.len() > 2,
    _ => args.len() == 1 || args.len() > 2,
  }
}

pub(crate) fn literal_type(lit: &Literal) -> Ty {
  match lit {
    Literal::String(_) => Ty::STRING,
    Literal::Integer(_) => Ty::INTEGER,
    Literal::Decimal(_) => Ty::DECIMAL,
    Literal::Unit => Ty::UNIT,
    Literal::Bool(_) => Ty::BOOL,
  }
}

impl Checker<'_> {
  /// The type an annotation stands for.
  pub(crate) fn lift(&mut self, t: &Type) -> Ty {
    match t {
      Type::Prim(p) => Ty::Prim(*p),
      Type::List(e) => Ty::list(self.lift(e)),
      Type::AnyList => Ty::list(Ty::Dyn),
      Type::ModRef(ifs) => Ty::ModRef(ModRef::Known {
        interfaces: ifs.clone(),
        module: None,
      }),
      Type::Object(s) => Ty::Object(self.schema_row(&s.fields)),
      Type::AnyObject => Ty::Object(Row::dynamic(BTreeMap::new())),
      Type::Table(s) => Ty::Table(self.schema_row(&s.fields)),
      Type::CapToken => Ty::Cap,
      Type::Any => Ty::Dyn,
    }
  }

  pub(crate) fn schema_row(&mut self, fields: &BTreeMap<kda_pact_value::Field, Type>) -> Row {
    Row::closed(fields.iter().map(|(k, t)| (k.clone(), self.lift(t))).collect())
  }

  /// A parameter's type: its annotation, or a variable to infer.
  pub(crate) fn arg_type(&mut self, a: &Arg) -> Ty {
    match &a.ty {
      Some(t) => self.lift(t),
      None => self.vars.fresh(),
    }
  }

  /// The common type of `types`, or `*` when they disagree.
  pub(crate) fn join(&mut self, types: &[Ty]) -> Ty {
    let Some((first, rest)) = types.split_first() else {
      return self.vars.fresh();
    };
    let mut common = first.clone();
    let agree = self.vars.trial(|v| {
      for t in rest {
        common = v.meet(&common, t)?;
      }
      Ok(())
    });
    if agree { common } else { Ty::Dyn }
  }

  pub(crate) fn check(&mut self, cx: &mut Cx<'_>, id: ExprId, expected: &Ty) {
    kda_pact_syntax::stack::grow(|| self.check_expr(cx, id, expected));
  }

  pub(crate) fn infer(&mut self, cx: &mut Cx<'_>, id: ExprId) -> Ty {
    kda_pact_syntax::stack::grow(|| self.infer_expr(cx, id))
  }

  fn check_expr<'a>(&mut self, cx: &mut Cx<'a>, id: ExprId, expected: &Ty) {
    let body: &'a Body = cx.body;
    let want = self.vars.shallow(expected);
    if matches!(want, Ty::Var(_)) {
      let found = self.infer(cx, id);
      self.unify_at(expected, &found, &cx.span(id));
      return;
    }
    match body.expr(id) {
      Expr::Form(Form::If(c, t, e)) => {
        self.check(cx, *c, &Ty::BOOL);
        let saved = cx.forget_tested(*c);
        self.check(cx, *t, &want);
        self.check(cx, *e, &want);
        cx.restore(saved);
      },
      Expr::List(items) if matches!(want, Ty::List(_)) => {
        let Ty::List(el) = &want else { return };
        for &item in items {
          self.check(cx, item, el);
        }
      },
      Expr::Lam { args, body } if matches!(want, Ty::Fun(..)) => {
        self.check_lam(cx, id, args, *body, &want);
      },
      Expr::Let {
        arg,
        value,
        body: inner,
      } => {
        let t = self.let_value(cx, arg, *value);
        cx.locals.push(t);
        self.check(cx, *inner, &want);
        cx.locals.pop();
      },
      Expr::Sequence(a, b) => {
        self.infer(cx, *a);
        self.check(cx, *b, &want);
      },
      Expr::Form(Form::Try(a, b)) => {
        self.check(cx, *a, &want);
        self.check(cx, *b, &want);
      },
      Expr::Form(Form::WithCapability(c, b)) => {
        self.check(cx, *c, &Ty::Cap);
        self.check(cx, *b, &want);
      },
      Expr::Form(Form::Pure(e)) => {
        self.check(cx, *e, &want);
      },
      Expr::Object(fields) if matches!(want, Ty::Object(_)) => {
        let Ty::Object(row) = &want else { return };
        let row = self.vars.row(row);
        let mut found = BTreeMap::new();
        for (f, e) in fields {
          let (f, e) = (f.clone(), *e);
          let t = match row.fields.get(&f) {
            Some(t) => {
              self.check(cx, e, t);
              t.clone()
            },
            None => self.infer(cx, e),
          };
          found.insert(f, t);
        }
        self.unify_at(&want, &Ty::Object(Row::closed(found)), &cx.span(id));
      },
      _ => {
        let found = self.infer(cx, id);
        self.unify_at(&want, &found, &cx.span(id));
      },
    }
  }

  fn check_lam(&mut self, cx: &mut Cx<'_>, id: ExprId, args: &[Arg], body: ExprId, expected: &Ty) {
    let mut cur = expected.clone();
    let mut types = Vec::with_capacity(args.len());
    for a in args {
      let Ty::Fun(p, r) = self.vars.shallow(&cur) else {
        let found = self.infer(cx, id);
        self.unify_at(expected, &found, &cx.span(id));
        return;
      };
      let t = match &a.ty {
        Some(ann) => {
          let t = self.lift(ann);
          self.unify_at(&p, &t, &a.span);
          t
        },
        None => *p,
      };
      types.push(t);
      cur = *r;
    }
    let n = types.len();
    cx.locals.extend(types);
    self.check(cx, body, &cur);
    cx.locals.truncate(cx.locals.len() - n);
  }

  fn let_value(&mut self, cx: &mut Cx<'_>, arg: &Arg, value: ExprId) -> Ty {
    if let Some(ann) = &arg.ty {
      let t = self.lift(ann);
      self.check(cx, value, &t);
      t
    } else {
      let t = self.infer(cx, value);
      self.solve_pending();
      if self.reporting {
        self.pending_locals.push((arg.name.clone(), cx.span(value), t.clone()));
      }
      t
    }
  }

  fn infer_expr<'a>(&mut self, cx: &mut Cx<'a>, id: ExprId) -> Ty {
    let body: &'a Body = cx.body;
    let span = cx.span(id);
    match body.expr(id) {
      Expr::Var(name) => match &name.kind {
        NameKind::Bound(i) => cx.local(*i),
        NameKind::TopLevel(module, _) => {
          let step = cx.pact.as_ref().map(|p| p.step);
          self.top_level(module, &name.text, &span, step)
        },
        NameKind::ModRef(module, implements) => Ty::ModRef(ModRef::Known {
          interfaces: implements.iter().cloned().collect::<BTreeSet<_>>(),
          module: Some(module.clone()),
        }),
        NameKind::Dynamic { member, index } => {
          let holder = cx.local(*index);
          self.dynamic(&holder, &name.text, member, &span).0
        },
      },
      Expr::Lam { args, body: inner } => {
        let types: Vec<Ty> = args.iter().map(|a| self.arg_type(a)).collect();
        cx.locals.extend(types.iter().cloned());
        let ret = self.infer(cx, *inner);
        cx.locals.truncate(cx.locals.len() - types.len());
        Ty::fun(types, ret)
      },
      Expr::Let {
        arg,
        value,
        body: inner,
      } => {
        let t = self.let_value(cx, arg, *value);
        cx.locals.push(t);
        let r = self.infer(cx, *inner);
        cx.locals.pop();
        r
      },
      Expr::App { func, args } => self.infer_app(cx, &span, *func, args),
      Expr::Sequence(a, b) => {
        self.infer(cx, *a);
        self.infer(cx, *b)
      },
      Expr::Nullary(e) => Ty::Nullary(Box::new(self.infer(cx, *e))),
      Expr::Form(form) => self.infer_form(cx, id, form),
      Expr::Builtin(b) => self.native(cx, *b, &[], &span),
      Expr::HostNative(_) => Ty::Dyn,
      Expr::Const(lit) => literal_type(lit),
      Expr::Value(v) => self.value_type(v),
      Expr::List(items) => {
        let types: Vec<Ty> = items.iter().map(|&e| self.infer(cx, e)).collect();
        let el = self.join(&types);
        Ty::list(el)
      },
      Expr::Object(fields) => {
        let mut row = BTreeMap::new();
        for (f, e) in fields {
          let (f, e) = (f.clone(), *e);
          let t = self.infer(cx, e);
          self.require("object", Constraint::Class(Class::Value, t.clone()), &cx.span(e));
          row.insert(f, t);
        }
        Ty::Object(Row::closed(row))
      },
    }
  }

  fn infer_form<'a>(&mut self, cx: &mut Cx<'a>, id: ExprId, form: &Form) -> Ty {
    let body: &'a Body = cx.body;
    match *form {
      Form::And(a, b) | Form::Or(a, b) => {
        self.check(cx, a, &Ty::BOOL);
        self.check(cx, b, &Ty::BOOL);
        Ty::BOOL
      },
      Form::If(c, t, e) => {
        self.check(cx, c, &Ty::BOOL);
        let saved = cx.forget_tested(c);
        let types = [self.infer(cx, t), self.infer(cx, e)];
        cx.restore(saved);
        self.join(&types)
      },
      Form::EnforceOne(message, tests) => {
        self.check(cx, message, &Ty::STRING);
        self.check(cx, tests, &Ty::list(Ty::BOOL));
        Ty::BOOL
      },
      Form::Enforce(test, message) => {
        self.check(cx, test, &Ty::BOOL);
        self.check(cx, message, &Ty::STRING);
        // `(enforce false msg)` never returns, so it fits any context, as
        // in the usual `(if ok value (enforce false "..."))`.
        if matches!(body.expr(test), Expr::Const(Literal::Bool(false))) {
          self.vars.fresh()
        } else {
          Ty::BOOL
        }
      },
      Form::WithCapability(cap, body) => {
        self.check(cx, cap, &Ty::Cap);
        self.infer(cx, body)
      },
      Form::Try(fallback, body) => {
        let types = [self.infer(cx, fallback), self.infer(cx, body)];
        self.join(&types)
      },
      Form::CreateUserGuard(e) => {
        let t = self.infer(cx, e);
        if matches!(body.expr(e), Expr::App { .. }) {
          self.require("create-user-guard", Constraint::Class(Class::Value, t), &cx.span(e));
        } else {
          self.report(
            cx.span(id),
            "`create-user-guard` expects a function application".to_owned(),
          );
        }
        Ty::GUARD
      },
      Form::Error(message) => {
        self.check(cx, message, &Ty::STRING);
        self.vars.fresh()
      },
      Form::Pure(e) => self.infer(cx, e),
    }
  }

  fn infer_app<'a>(&mut self, cx: &mut Cx<'a>, span: &Span, func: ExprId, args: &[ExprId]) -> Ty {
    let body: &'a Body = cx.body;
    let ft = match body.expr(func) {
      Expr::Builtin(b) => self.native(cx, *b, args, span),
      Expr::Lam {
        args: params,
        body: form,
      } if is_condition_lambda(params) && misapplied(body.expr(*form), args) => {
        return self.misapplied_condition(cx, span, body.expr(*form), args);
      },
      Expr::Var(Name {
        text,
        kind: NameKind::Dynamic { member, index },
      }) => {
        let holder = cx.local(*index);
        let (ft, declared) = self.dynamic(&holder, text, member, &cx.span(func));
        let Some(declared) = declared else {
          return self.apply(cx, span, ft, args);
        };
        // Mismatches at the call's own arguments, or in its arity, are
        // against the interface's declaration.
        let mark = self.diagnostics.len();
        let ret = self.apply(cx, span, ft, args);
        for d in &mut self.diagnostics[mark..] {
          if &d.span == span || args.iter().any(|&a| body.span(a) == &d.span) {
            d.related.push(declared.clone());
          }
        }
        return ret;
      },
      _ => self.infer(cx, func),
    };
    self.apply(cx, span, ft, args)
  }

  /// Applies a function of type `ft` to `args`.
  fn apply(&mut self, cx: &mut Cx<'_>, span: &Span, mut ft: Ty, args: &[ExprId]) -> Ty {
    let body = cx.body;
    if args.is_empty() {
      return match self.vars.shallow(&ft) {
        Ty::Nullary(r) => *r,
        // Applying a function of parameters to no arguments is the
        // function itself, partially applied to nothing.
        f @ (Ty::Dyn | Ty::Fun(..)) => f,
        Ty::Var(_) => {
          let r = self.vars.fresh();
          self.unify_at(&ft, &Ty::Nullary(Box::new(r.clone())), span);
          r
        },
        t => {
          let message = format!("{} is not a function", self.printed(&t));
          self.report(span.clone(), message);
          Ty::Dyn
        },
      };
    }
    if let Some((params, ret)) = self.params(&ft, args.len()) {
      // Lambdas last: the other arguments often fix the types a lambda's
      // parameters stand for, as `fold`'s initial value does.
      let is_lambda = |&(a, _): &(ExprId, Ty)| matches!(body.expr(a), Expr::Lam { .. });
      let pairs: Vec<(ExprId, Ty)> = args.iter().copied().zip(params).collect();
      let (lambdas, values): (Vec<_>, Vec<_>) = pairs.into_iter().partition(is_lambda);
      for (arg, p) in values {
        self.check(cx, arg, &p);
      }
      if !lambdas.is_empty() {
        self.solve_pending();
      }
      for (arg, p) in lambdas {
        self.check(cx, arg, &p);
      }
      return ret;
    }
    for (i, &arg) in args.iter().enumerate() {
      match self.vars.shallow(&ft) {
        Ty::Fun(p, r) => {
          self.check(cx, arg, &p);
          ft = *r;
        },
        Ty::Dyn => {
          self.infer(cx, arg);
        },
        Ty::Var(_) => {
          let (p, r) = (self.vars.fresh(), self.vars.fresh());
          self.unify_at(&ft, &Ty::Fun(Box::new(p.clone()), Box::new(r.clone())), span);
          self.check(cx, arg, &p);
          ft = r;
        },
        t => {
          let message = if i == 0 {
            format!("{} is not a function of arguments", self.printed(&t))
          } else {
            format!("too many arguments: {} given, {i} expected", args.len())
          };
          self.report(span.clone(), message);
          for &rest in &args[i..] {
            self.infer(cx, rest);
          }
          return Ty::Dyn;
        },
      }
    }
    ft
  }

  /// `and`, `or` or `enforce` given other than two arguments, which
  /// lowering turns into a call of a two-parameter lambda: too many
  /// arguments fail, and `enforce` with only a condition builds a function
  /// instead of testing anything.
  fn misapplied_condition(&mut self, cx: &mut Cx<'_>, span: &Span, form: &Expr, args: &[ExprId]) -> Ty {
    let (name, wants) = match form {
      Expr::Form(Form::And(..)) => ("and", "two conditions"),
      Expr::Form(Form::Or(..)) => ("or", "two conditions"),
      _ => ("enforce", "a condition and a message"),
    };
    let message = format!(
      "`{name}` takes {wants}, given {} argument{}",
      args.len(),
      if args.len() == 1 { "" } else { "s" }
    );
    self.report(span.clone(), message);
    for &a in args {
      self.infer(cx, a);
    }
    Ty::BOOL
  }

  /// The first `n` parameter types of function type `ft` and the type it
  /// returns after them, if it takes that many.
  fn params(&mut self, ft: &Ty, n: usize) -> Option<(Vec<Ty>, Ty)> {
    let mut params = Vec::with_capacity(n);
    let mut cur = ft.clone();
    for _ in 0..n {
      match self.vars.shallow(&cur) {
        Ty::Fun(p, r) => {
          params.push(*p);
          cur = *r;
        },
        _ => return None,
      }
    }
    Some((params, cur))
  }

  fn printed(&self, t: &Ty) -> String {
    Printer::default().ty(&self.vars.zonk(t))
  }
}

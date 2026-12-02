//! Definitions: each gets a scheme, inferred on first use. A module's own
//! definitions come in dependency order, and a dependency in another
//! module is inferred when first referenced, its diagnostics left to the
//! check of its own module.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use kda_pact_ir::{
  Arg, Body, CapMeta, ConstValue, Def, DefCap, DefConst, DefPact, Defun, Expr, ExprId, IfDef, Interface, ManagedMeta,
  Module, ModuleData, Name, NameKind, Span, Step,
};
use kda_pact_value::{ModuleHash, ModuleName, PactValue, Text, Type};

use crate::expr::{Cx, PactCx};
use crate::natives::interface_names;
use crate::ty::{Kind, ModRef, Printer, Row, Scheme, Ty};
use crate::{Checker, Entry, LocalType, Related, Report, Signature};

struct SccMember {
  key: (ModuleName, ModuleHash, Text),
  args: Vec<Ty>,
  ret: Ty,
  fun_ty: Ty,
}

/// The expression a function's body evaluates: the body inside the
/// lambda lowering wraps it in.
fn function_body(body: &Body) -> ExprId {
  match body.expr(body.root()) {
    Expr::Lam { body, .. } | Expr::Nullary(body) => *body,
    _ => body.root(),
  }
}

impl Checker<'_> {
  /// Checks every definition of `module`.
  pub fn check_module(&mut self, module: &Arc<Module>) -> Report {
    self.target = Some(module.clone());
    self.diagnostics.clear();
    self.pending_locals.clear();
    self.locals.clear();
    // Types cached while the module was a dependency were inferred without
    // reporting; checking it infers them again.
    self.schemes.retain(|(name, _, _), _| name != &module.name);
    let mut signatures = Vec::new();
    for (idx, def) in module.defs.iter().enumerate() {
      if let Some(scheme) = self.def_scheme_in(module, idx) {
        signatures.push(signature(def.name(), &scheme.ty));
      }
    }
    self.target = None;
    Report {
      module: module.name.clone(),
      diagnostics: self.take_diagnostics(),
      signatures,
      locals: std::mem::take(&mut self.locals),
    }
  }

  /// Checks the constants of `interface` against their annotations.
  pub fn check_interface(&mut self, interface: &Interface) -> Report {
    self.diagnostics.clear();
    self.pending_locals.clear();
    self.locals.clear();
    self.reporting = true;
    let mut signatures = Vec::new();
    for def in &interface.defs {
      let ty = match def {
        IfDef::Const(c) => {
          let ty = self.const_type(c);
          self.generalize(&ty).ty
        },
        _ => self.interface_member(def),
      };
      signatures.push(signature(def.name(), &ty));
    }
    self.reporting = false;
    Report {
      module: interface.name.clone(),
      diagnostics: self.take_diagnostics(),
      signatures,
      locals: Vec::new(),
    }
  }

  /// The diagnostics so far, in source order.
  fn take_diagnostics(&mut self) -> Vec<crate::Diagnostic> {
    let mut out = std::mem::take(&mut self.diagnostics);
    out.sort_by(|a, b| {
      let key = |d: &crate::Diagnostic| (d.span.source.as_str().to_owned(), d.span.start.line, d.span.start.col);
      key(a).cmp(&key(b))
    });
    out
  }

  fn def_scheme_in(&mut self, module: &Module, def_idx: usize) -> Option<Arc<Scheme>> {
    let def = &module.defs[def_idx];
    let key = (module.name.clone(), module.hash.clone(), Text::from(def.name()));
    match self.schemes.get(&key) {
      Some(Entry::Done(s)) => return Some(s.clone()),
      Some(Entry::InProgress | Entry::Rec(_)) => return None,
      None => {},
    }
    if let Some(scc) = cyclic_defun_scc(module, def_idx) {
      self.infer_defun_scc(module, &scc);
      return match self.schemes.get(&key) {
        Some(Entry::Done(s)) => Some(s.clone()),
        _ => None,
      };
    }
    self.def_scheme(&module.name, &module.hash, def)
  }

  fn infer_defun_scc(&mut self, module: &Module, scc: &[usize]) {
    let outer_pending = std::mem::take(&mut self.pending);
    let outer_locals = std::mem::take(&mut self.pending_locals);
    let reporting = self.target.as_ref().is_some_and(|m| m.name == module.name);
    let outer_reporting = std::mem::replace(&mut self.reporting, reporting);

    let mut members = Vec::with_capacity(scc.len());
    for &idx in scc {
      let Def::Defun(d) = &module.defs[idx] else {
        continue;
      };
      let args: Vec<Ty> = d.args.iter().map(|a| self.arg_type(a)).collect();
      let ret = match &d.spec.ty {
        Some(t) => self.lift(t),
        None => self.vars.fresh(),
      };
      let fun_ty = Ty::fun(args.clone(), ret.clone());
      let key = (module.name.clone(), module.hash.clone(), d.spec.name.clone());
      self.schemes.insert(key.clone(), Entry::Rec(fun_ty.clone()));
      members.push(SccMember { key, args, ret, fun_ty });
    }

    for (&idx, member) in scc.iter().zip(&members) {
      let Def::Defun(d) = &module.defs[idx] else {
        continue;
      };
      let mut cx = Cx {
        body: &d.body,
        locals: member.args.clone(),
        pact: None,
      };
      let body = function_body(&d.body);
      if d.spec.ty.is_some() {
        self.check(&mut cx, body, &member.ret);
      } else {
        let found = self.infer(&mut cx, body);
        self.unify_at(&member.ret, &found, &cx.span(body));
      }
    }

    let fun_tys: Vec<Ty> = members.iter().map(|m| m.fun_ty.clone()).collect();
    let schemes = self.generalize_group(&fun_tys);

    if reporting {
      let recorded = std::mem::take(&mut self.pending_locals);
      for (name, value_span, raw_ty) in recorded {
        let resolved = self.vars.zonk(&raw_ty);
        let fixed = resolved.ground();
        let ty = Printer::default().ty(&resolved);
        self.locals.push(LocalType {
          name,
          value_span,
          ty,
          fixed,
        });
      }
    }

    self.reporting = outer_reporting;
    self.pending_locals = outer_locals;
    self.pending = outer_pending;

    for (member, scheme) in members.into_iter().zip(schemes) {
      self.schemes.insert(member.key, Entry::Done(Arc::new(scheme)));
    }
  }

  fn def_scheme(&mut self, module: &ModuleName, hash: &ModuleHash, def: &Def) -> Option<Arc<Scheme>> {
    let key = (module.clone(), hash.clone(), Text::from(def.name()));
    match self.schemes.get(&key) {
      Some(Entry::Done(s)) => return Some(s.clone()),
      Some(Entry::InProgress | Entry::Rec(_)) => return None,
      None => {},
    }
    self.schemes.insert(key.clone(), Entry::InProgress);
    let outer_pending = std::mem::take(&mut self.pending);
    let outer_locals = std::mem::take(&mut self.pending_locals);
    let reporting = self.target.as_ref().is_some_and(|m| &m.name == module);
    let outer_reporting = std::mem::replace(&mut self.reporting, reporting);
    let scheme = self.infer_def(def).map(Arc::new);
    if reporting {
      let recorded = std::mem::take(&mut self.pending_locals);
      for (name, value_span, raw_ty) in recorded {
        let resolved = self.vars.zonk(&raw_ty);
        let fixed = resolved.ground();
        let ty = Printer::default().ty(&resolved);
        self.locals.push(LocalType {
          name,
          value_span,
          ty,
          fixed,
        });
      }
    }
    self.reporting = outer_reporting;
    self.pending_locals = outer_locals;
    self.pending = outer_pending;
    match &scheme {
      Some(s) => self.schemes.insert(key, Entry::Done(s.clone())),
      None => self.schemes.remove(&key),
    };
    scheme
  }

  fn infer_def(&mut self, def: &Def) -> Option<Scheme> {
    Some(match def {
      Def::Defun(d) => self.infer_defun(d),
      Def::Const(c) => {
        let ty = self.const_type(c);
        self.generalize(&ty)
      },
      Def::Cap(c) => self.infer_defcap(c),
      Def::Pact(p) => self.infer_defpact(p),
      Def::Table(t) => Scheme::mono(Ty::Table(self.schema_row(&t.schema.fields))),
      Def::Schema(_) => return None,
    })
  }

  fn infer_defun(&mut self, d: &Defun) -> Scheme {
    let args: Vec<Ty> = d.args.iter().map(|a| self.arg_type(a)).collect();
    let mut cx = Cx {
      body: &d.body,
      locals: args.clone(),
      pact: None,
    };
    let body = function_body(&d.body);
    let ret = self.result(&mut cx, body, d.spec.ty.as_ref());
    self.generalize(&Ty::fun(args, ret))
  }

  /// The type of `body`, checked against the annotation if there is one.
  fn result(&mut self, cx: &mut Cx<'_>, body: ExprId, annotation: Option<&Type>) -> Ty {
    match annotation {
      Some(t) => {
        let t = self.lift(t);
        self.check(cx, body, &t);
        t
      },
      None => self.infer(cx, body),
    }
  }

  fn infer_defcap(&mut self, d: &DefCap) -> Scheme {
    let args: Vec<Ty> = d.args.iter().map(|a| self.arg_type(a)).collect();
    let mut cx = Cx {
      body: &d.body,
      locals: args.clone(),
      pact: None,
    };
    let root = d.body.root();
    self.result(&mut cx, root, d.spec.ty.as_ref());
    if let CapMeta::Managed(ManagedMeta::User { index, manager, .. }) = &d.meta
      && let Some(param) = args.get(*index as usize)
    {
      let found = self.top_level(&manager.module, &manager.name, &d.span, None);
      let expected = Ty::fun(vec![param.clone(), param.clone()], param.clone());
      if !self.vars.trial(|v| v.unify(&expected, &found)) {
        let mut p = Printer::default();
        let message = format!(
          "manager function {} must have type {}, found {}",
          manager.name,
          p.ty(&self.vars.zonk(&expected)),
          p.ty(&self.vars.zonk(&found)),
        );
        self.report(d.span.clone(), message);
      }
    }
    self.generalize(&Ty::fun(args, Ty::Cap))
  }

  fn infer_defpact(&mut self, d: &DefPact) -> Scheme {
    let args: Vec<Ty> = d.args.iter().map(|a| self.arg_type(a)).collect();
    let yields: Vec<_> = d.steps.iter().map(|_| self.vars.fresh_var(Kind::Row)).collect();
    let mut results = Vec::with_capacity(d.steps.len());
    for (step, s) in d.steps.iter().enumerate() {
      // A Pact 4 entity step fails when run, but its code is still code.
      let (entity, bodies): (Option<&Body>, Vec<&Body>) = match s {
        Step::Plain(b) => (None, vec![b]),
        Step::WithRollback(b, rollback) => (None, vec![b, rollback]),
        Step::LegacyEntity { entity, body } => (Some(entity), vec![body]),
        Step::LegacyEntityWithRollback { entity, body, rollback } => (Some(entity), vec![body, rollback]),
      };
      let pact = Some(PactCx {
        step,
        yields: yields.clone(),
      });
      if let Some(entity) = entity {
        let mut cx = Cx {
          body: entity,
          locals: args.clone(),
          pact: pact.clone(),
        };
        self.check(&mut cx, entity.root(), &Ty::STRING);
      }
      for (i, body) in bodies.into_iter().enumerate() {
        let mut cx = Cx {
          body,
          locals: args.clone(),
          pact: pact.clone(),
        };
        let t = self.infer(&mut cx, body.root());
        if i == 0 {
          results.push(t);
        }
      }
    }
    // Starting a defpact runs its first step, whose value the call returns.
    let ret = results.first().cloned().unwrap_or(Ty::Dyn);
    let steps: Vec<Ty> = results.into_iter().map(|r| Ty::fun(args.clone(), r)).collect();
    self.generalize_steps(&Ty::fun(args, ret), &steps)
  }

  fn const_type(&mut self, c: &DefConst) -> Ty {
    let found = match &c.value {
      ConstValue::Value(v) => self.value_type(v),
      ConstValue::Term(body) => {
        let mut cx = Cx {
          body,
          locals: Vec::new(),
          pact: None,
        };
        self.infer(&mut cx, body.root())
      },
    };
    match &c.spec.ty {
      Some(t) => {
        let t = self.lift(t);
        self.unify_at(&t, &found, &c.span);
        t
      },
      None => found,
    }
  }

  pub(crate) fn value_type(&mut self, v: &PactValue) -> Ty {
    match v {
      PactValue::String(_) => Ty::STRING,
      PactValue::Integer(_) => Ty::INTEGER,
      PactValue::Decimal(_) => Ty::DECIMAL,
      PactValue::Bool(_) => Ty::BOOL,
      PactValue::Unit => Ty::UNIT,
      PactValue::Time(_) => Ty::TIME,
      PactValue::List(items) => {
        let types: Vec<Ty> = items.iter().map(|i| self.value_type(i)).collect();
        Ty::list(self.join(&types))
      },
      PactValue::Object(o) => Ty::Object(Row::closed(
        o.iter().map(|(k, v)| (k.clone(), self.value_type(v))).collect(),
      )),
      PactValue::Guard(_) => Ty::GUARD,
      PactValue::ModRef(m) => Ty::ModRef(ModRef::Known {
        interfaces: m.implements.clone(),
        module: Some(m.module.clone()),
      }),
      PactValue::CapToken(_) => Ty::Cap,
      PactValue::Table(t) => Ty::Table(self.schema_row(&t.schema.fields)),
    }
  }

  /// The type of a module member or interface constant named in code, in
  /// step `step` of a defpact if the code is in one.
  pub(crate) fn top_level(&mut self, module: &ModuleName, name: &str, span: &Span, step: Option<usize>) -> Ty {
    match self.module_data(module) {
      Some(ModuleData::Module(m)) => {
        let key = (m.name.clone(), m.hash.clone(), Text::from(name));
        if let Some(Entry::Rec(ty)) = self.schemes.get(&key) {
          return ty.clone();
        }
        let Some(idx) = m.defs.iter().position(|d| d.name() == name) else {
          return Ty::Dyn;
        };
        let Some(scheme) = self.def_scheme_in(&m, idx) else {
          return Ty::Dyn;
        };
        match (self.instantiate_at(&scheme, span, step), step) {
          (Some(t), _) => t,
          (None, Some(i)) => {
            self.report(
              span.clone(),
              format!("defpact {name} has no step {i} to run in this step"),
            );
            Ty::Dyn
          },
          (None, None) => Ty::Dyn,
        }
      },
      Some(ModuleData::Interface(i)) => match i.defs.iter().find(|d| d.name() == name) {
        Some(IfDef::Const(c)) => {
          let outer = std::mem::replace(&mut self.reporting, false);
          let t = self.const_type(c);
          self.reporting = outer;
          t
        },
        Some(d) => self.interface_member(d),
        None => Ty::Dyn,
      },
      None => Ty::Dyn,
    }
  }

  /// The type of `member` called through `holder`, the local `name`, and
  /// the interface declaration that gives it. The runtime calls the member
  /// of whichever module the reference holds, which implements every
  /// interface of `holder`'s type and matches each one's declaration
  /// exactly, so that declaration is the member's type.
  pub(crate) fn dynamic(&mut self, holder: &Ty, name: &str, member: &str, span: &Span) -> (Ty, Option<Related>) {
    let interfaces = match self.vars.shallow(holder) {
      Ty::ModRef(ModRef::Known { interfaces, .. }) => interfaces,
      Ty::Var(_) => {
        let modref = Ty::ModRef(ModRef::Var(self.vars.fresh_var(Kind::ModRef)));
        self.unify_at(&modref, holder, span);
        return (Ty::Dyn, None);
      },
      Ty::Dyn | Ty::ModRef(ModRef::Var(_)) => return (Ty::Dyn, None),
      other => {
        let message = format!(
          "`{name}::{member}` calls through a module reference, but `{name}` is {}",
          Printer::default().ty(&self.vars.zonk(&other))
        );
        self.report(span.clone(), message);
        return (Ty::Dyn, None);
      },
    };
    let mut declared: Vec<(ModuleName, IfDef)> = Vec::new();
    let mut seen = Vec::new();
    for iface in &interfaces {
      // An interface the source cannot supply leaves the member's type
      // unknown rather than wrong.
      let Some(ModuleData::Interface(i)) = self.module_data(iface) else {
        return (Ty::Dyn, None);
      };
      seen.push(Related {
        span: i.span.clone(),
        message: format!("interface {iface} is declared here"),
      });
      if let Some(def) = i.defs.iter().find(|d| d.name() == member) {
        declared.push((iface.clone(), def.clone()));
      }
    }
    let Some((first, def)) = declared.first() else {
      if !interfaces.is_empty() {
        let names: Vec<ModuleName> = interfaces.into_iter().collect();
        self.report_related(
          span.clone(),
          format!("no interface among {} declares `{member}`", interface_names(&names)),
          seen,
        );
      }
      return (Ty::Dyn, None);
    };
    if let Some((other, clash)) = declared.iter().skip(1).find(|(_, d)| !same_declaration(def, d)) {
      let message = format!("no module implements both {first} and {other}: they declare `{member}` differently");
      let related = vec![declared_at(first, def), declared_at(other, clash)];
      self.report_related(span.clone(), message, related);
      return (Ty::Dyn, None);
    }
    let related = declared_at(first, def);
    (self.interface_member(def), Some(related))
  }

  /// The declared type of an interface member; an unannotated parameter or
  /// result is `*`, as implementations may differ in it.
  fn interface_member(&mut self, def: &IfDef) -> Ty {
    match def {
      IfDef::Defun(f) => self.signature(&f.args, f.spec.ty.as_ref(), Ty::Dyn),
      IfDef::Pact(p) => self.signature(&p.args, p.spec.ty.as_ref(), Ty::Dyn),
      IfDef::Cap(c) => self.signature(&c.args, None, Ty::Cap),
      IfDef::Const(c) => {
        let outer = std::mem::replace(&mut self.reporting, false);
        let t = self.const_type(c);
        self.reporting = outer;
        t
      },
      IfDef::Schema(_) => Ty::Dyn,
    }
  }

  fn signature(&mut self, args: &[Arg], ret: Option<&Type>, unannotated: Ty) -> Ty {
    let params = args
      .iter()
      .map(|a| a.ty.as_ref().map_or(Ty::Dyn, |t| self.lift(t)))
      .collect();
    let ret = ret.map_or(unannotated, |t| self.lift(t));
    Ty::fun(params, ret)
  }
}

/// Whether an implementation of one declaration also implements the
/// other: implementations must repeat a declaration's parameter names and
/// annotations exactly.
fn same_declaration(a: &IfDef, b: &IfDef) -> bool {
  let same_args =
    |x: &[Arg], y: &[Arg]| x.len() == y.len() && x.iter().zip(y).all(|(p, q)| p.name == q.name && p.ty == q.ty);
  match (a, b) {
    (IfDef::Defun(f), IfDef::Defun(g)) => f.spec.ty == g.spec.ty && same_args(&f.args, &g.args),
    (IfDef::Pact(f), IfDef::Pact(g)) => f.spec.ty == g.spec.ty && same_args(&f.args, &g.args),
    (IfDef::Cap(f), IfDef::Cap(g)) => f.spec.ty == g.spec.ty && same_args(&f.args, &g.args),
    (IfDef::Const(f), IfDef::Const(g)) => f.spec.ty == g.spec.ty,
    (IfDef::Schema(f), IfDef::Schema(g)) => f.schema.fields == g.schema.fields,
    _ => false,
  }
}

fn declared_at(interface: &ModuleName, def: &IfDef) -> Related {
  let span = match def {
    IfDef::Defun(d) => &d.spec.span,
    IfDef::Pact(d) => &d.spec.span,
    IfDef::Cap(d) => &d.spec.span,
    IfDef::Const(d) => &d.spec.span,
    IfDef::Schema(d) => &d.span,
  };
  Related {
    span: span.clone(),
    message: format!("`{}` is declared here, in interface {interface}", def.name()),
  }
}

fn signature(name: &str, ty: &Ty) -> Signature {
  let (params, result) = match ty {
    Ty::Fun(..) | Ty::Nullary(_) => {
      let (params, result) = ty.params_and_result();
      (params.into_iter().map(Ty::ground).collect(), result.ground())
    },
    _ => (Vec::new(), ty.ground()),
  };
  Signature {
    name: Text::from(name),
    ty: Printer::default().ty(ty),
    params,
    result,
  }
}

/// Returns the sorted `module.defs` indices of the strongly connected
/// component of `Def::Defun`s containing `target_idx` if `target_idx`
/// lies on at least one intra-module `Defun` cycle, or `None` otherwise.
fn cyclic_defun_scc(module: &Module, target_idx: usize) -> Option<Vec<usize>> {
  if !matches!(module.defs.get(target_idx), Some(Def::Defun(_))) {
    return None;
  }
  let mut defun_by_name: BTreeMap<&str, usize> = BTreeMap::new();
  for (idx, def) in module.defs.iter().enumerate() {
    if matches!(def, Def::Defun(_)) {
      defun_by_name.insert(def.name(), idx);
    }
  }
  let calls_of = |idx: usize| -> Vec<usize> {
    let Def::Defun(d) = &module.defs[idx] else {
      return Vec::new();
    };
    let mut edges = Vec::new();
    let len = u32::try_from(d.body.len()).unwrap_or(u32::MAX);
    for i in 0..len {
      if let Expr::Var(Name {
        text,
        kind: NameKind::TopLevel(mod_name, hash),
      }) = d.body.expr(ExprId(i))
        && mod_name == &module.name
        && hash == &module.hash
        && let Some(&callee) = defun_by_name.get(&**text)
        && !edges.contains(&callee)
      {
        edges.push(callee);
      }
    }
    edges
  };

  let mut fwd: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
  let mut visited = BTreeSet::new();
  let mut stack = Vec::new();
  let start_edges = calls_of(target_idx);
  for &next in &start_edges {
    if visited.insert(next) {
      stack.push(next);
    }
  }
  fwd.insert(target_idx, start_edges);
  while let Some(u) = stack.pop() {
    let edges = fwd.entry(u).or_insert_with(|| calls_of(u)).clone();
    for next in edges {
      if visited.insert(next) {
        stack.push(next);
      }
    }
  }
  if !visited.contains(&target_idx) {
    return None;
  }

  let mut rev: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
  for &u in &visited {
    if let Some(edges) = fwd.get(&u) {
      for &v in edges {
        if visited.contains(&v) {
          rev.entry(v).or_default().push(u);
        }
      }
    }
  }

  let mut scc_set = BTreeSet::new();
  let mut bwd_stack = vec![target_idx];
  scc_set.insert(target_idx);
  while let Some(u) = bwd_stack.pop() {
    if let Some(preds) = rev.get(&u) {
      for &p in preds {
        if scc_set.insert(p) {
          bwd_stack.push(p);
        }
      }
    }
  }
  Some(scc_set.into_iter().collect())
}

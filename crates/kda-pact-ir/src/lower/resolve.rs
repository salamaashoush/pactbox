//! Name resolution: surface terms to IR bodies with de Bruijn locals and
//! pinned module members, in the reference's lookup order.

use std::collections::{BTreeMap, BTreeSet};

use kda_pact_value::{FullyQualifiedName, ModuleHash, ModuleName, NamespaceName, QualifiedName, Schema, Text, Type};

use super::desugar::{FormKind, Head, Node, PName, SArg, SDef, SDefKind, SMeta, SStep, SType, Signature, Term, TyName};
use crate::bind::Rebound;
use crate::def::{
  CapMeta, Def, DefCap, DefConst, DefKind, DefPact, DefSchema, DefTable, Defun, IfCapMeta, IfDef, IfDefCap, IfDefPact,
  IfDefun, IfManaged, Import, ManagedMeta, Step,
};
use crate::env::{LowerEnv, ModuleData};
use crate::error::{LowerError, LowerErrorKind as K};
use crate::term::{Arg, Body, ConstValue, Expr, ExprId, Form, Name, NameKind, Span};

/// The module or interface being lowered.
pub(super) struct Current {
  pub name: ModuleName,
  pub implements: Vec<ModuleName>,
  pub interface: bool,
}

/// A member of a module in scope by its bare name.
#[derive(Clone)]
struct Member {
  module: ModuleName,
  hash: ModuleHash,
  kind: DefKind,
}

pub(super) struct Resolver<'e, E: LowerEnv> {
  pub env: &'e mut E,
  pub current: Option<Current>,
  pub deps: BTreeSet<ModuleName>,
  /// Two-part names the binding read as a moved namespace.
  pub rebound: Vec<Rebound>,
  in_defcap: bool,
  /// Imports and the current module's definitions renamed so far.
  scope: BTreeMap<Text, Member>,
  /// The current module's definitions for `module.member` references.
  own: BTreeMap<Text, Member>,
  /// Locals, innermost last; a local's position is its binder level.
  locals: Vec<Text>,
  /// Top-level names this lowering added to the environment, which the
  /// reference consults after the scope rather than as part of it.
  added: BTreeSet<Text>,
  body: Body,
}

type Res<T, E> = Result<T, <E as LowerEnv>::Error>;

fn fail<T, E: LowerEnv>(kind: K, span: &Span) -> Res<T, E> {
  Err(LowerError::new(kind, span.clone()).into())
}

impl<'e, E: LowerEnv> Resolver<'e, E> {
  pub(super) fn new(env: &'e mut E) -> Self {
    Self {
      env,
      current: None,
      deps: BTreeSet::new(),
      rebound: Vec::new(),
      in_defcap: false,
      scope: BTreeMap::new(),
      own: BTreeMap::new(),
      locals: Vec::new(),
      added: BTreeSet::new(),
      body: Body::default(),
    }
  }

  /// `mangleNamespace`: a root name moves into the active namespace.
  pub(super) fn mangle(&self, name: Text) -> ModuleName {
    ModuleName::new(name, self.env.namespace())
  }

  fn current_name(&self) -> Option<&ModuleName> {
    self.current.as_ref().map(|c| &c.name)
  }

  /// Adds a top-level name unless one is already there; the reference's
  /// map union keeps the existing entry.
  fn add_top_level(&mut self, name: &Text, fqn: FullyQualifiedName, kind: DefKind) {
    if self.env.top_level(name).is_none() {
      self.env.bind_top_level(name.clone(), fqn, kind);
      self.added.insert(name.clone());
    }
  }

  /// A REPL definition replaces any earlier top-level name.
  pub(super) fn replace_top_level(&mut self, name: &Text, fqn: FullyQualifiedName, kind: DefKind) {
    if self.env.top_level(name).is_none() {
      self.added.insert(name.clone());
    }
    self.env.bind_top_level(name.clone(), fqn, kind);
  }

  pub(super) fn bind_own(&mut self, name: &Text, hash: &ModuleHash, kind: DefKind, own: bool) {
    let Some(module) = self.current_name().cloned() else {
      return;
    };
    let member = Member {
      module,
      hash: hash.clone(),
      kind,
    };
    if own {
      self.own.insert(name.clone(), member.clone());
    }
    self.scope.insert(name.clone(), member);
  }

  // Modules.

  fn get_module_data(&mut self, name: &ModuleName, span: &Span) -> Res<ModuleData, E> {
    match self.env.lookup_module_data(name, span)? {
      Some(md) => Ok(md),
      None => fail::<_, E>(K::ModuleDoesNotExist(name.clone()), span),
    }
  }

  /// `resolveModuleData`: a root name not found is retried in the active
  /// namespace, where its absence is an execution error.
  pub(super) fn resolve_module_data(&mut self, name: &ModuleName, span: &Span) -> Res<ModuleData, E> {
    if let Some(md) = self.env.lookup_module_data(name, span)? {
      return Ok(md);
    }
    match (&name.namespace, self.env.namespace()) {
      (None, Some(ns)) => self.get_module_data(&ModuleName::new(name.name.clone(), Some(ns)), span),
      _ => fail::<_, E>(K::NoSuchModule(name.clone()), span),
    }
  }

  fn module_ref_of(md: &ModuleData, asked: &ModuleName, span: &Span) -> Res<(ModuleName, Vec<ModuleName>), E> {
    match md {
      ModuleData::Module(m) => Ok((m.name.clone(), m.implements.clone())),
      ModuleData::Interface(_) => fail::<_, E>(K::InvalidModuleReference(asked.clone()), span),
    }
  }

  fn interface_of(md: &ModuleData, asked: &ModuleName, span: &Span) -> Res<ModuleName, E> {
    match md {
      ModuleData::Interface(i) => Ok(i.name.clone()),
      ModuleData::Module(_) => fail::<_, E>(K::InvalidModuleReference(asked.clone()), span),
    }
  }

  /// `resolveModuleName`: a module used as a value.
  fn resolve_module_name(&mut self, name: &ModuleName, span: &Span) -> Res<(ModuleName, Vec<ModuleName>), E> {
    let current = match &self.current {
      Some(c) if !c.interface => Some((c.name.clone(), c.implements.clone())),
      _ => None,
    };
    let Some((curr, implements)) = current else {
      let md = self.resolve_module_data(name, span)?;
      return Self::module_ref_of(&md, name, span);
    };
    if &curr == name {
      return Ok((curr, implements));
    }
    if let Some(md) = self.env.lookup_module_data(name, span)? {
      return Self::module_ref_of(&md, name, span);
    }
    match (&name.namespace, self.env.namespace()) {
      (None, Some(ns)) => {
        let mangled = ModuleName::new(name.name.clone(), Some(ns));
        if mangled == curr {
          Ok((curr, implements))
        } else {
          let md = self.get_module_data(&mangled, span)?;
          Self::module_ref_of(&md, name, span)
        }
      },
      _ => fail::<_, E>(K::NoSuchModule(name.clone()), span),
    }
  }

  /// `resolveInterfaceName`, for `implements` and `module{...}` types.
  pub(super) fn resolve_interface_name(&mut self, name: &ModuleName, span: &Span) -> Res<ModuleName, E> {
    let curr = match &self.current {
      Some(c) if c.interface => Some(c.name.clone()),
      _ => None,
    };
    let Some(curr) = curr else {
      let md = self.resolve_module_data(name, span)?;
      return Self::interface_of(&md, name, span);
    };
    if &curr == name {
      return Ok(curr);
    }
    match self.env.lookup_module_data(name, span)? {
      Some(ModuleData::Interface(_)) => return Ok(name.clone()),
      Some(ModuleData::Module(_)) => return fail::<_, E>(K::InvalidModuleReference(name.clone()), span),
      None => {},
    }
    match (&name.namespace, self.env.namespace()) {
      (None, Some(ns)) => {
        let mangled = ModuleName::new(name.name.clone(), Some(ns));
        if mangled == curr {
          Ok(curr)
        } else {
          let md = self.get_module_data(&mangled, span)?;
          Self::interface_of(&md, name, span)
        }
      },
      _ => fail::<_, E>(K::NoSuchModule(name.clone()), span),
    }
  }

  /// `handleImport`: checks the pinned hash, then the imported names, and
  /// brings the members into scope and into the top-level map.
  pub(super) fn import(&mut self, import: &Import, span: &Span) -> Res<(), E> {
    let md = self.resolve_module_data(&import.module, span)?;
    if let Some(h) = &import.hash
      && h != md.hash()
    {
      return fail::<_, E>(
        K::InvalidImportModuleHash(import.module.clone(), md.hash().clone()),
        span,
      );
    }
    let members: Vec<(Text, DefKind)> = match &md {
      ModuleData::Module(m) => m.defs.iter().map(|d| (Text::from(d.name()), d.kind())).collect(),
      ModuleData::Interface(i) => i
        .defs
        .iter()
        .filter_map(|d| Some((Text::from(d.name()), d.kind()?)))
        .collect(),
    };
    let wanted: Option<BTreeSet<&Text>> = import.imported.as_ref().map(|names| names.iter().collect());
    if let Some(wanted) = &wanted {
      let have: BTreeSet<&Text> = members.iter().map(|(n, _)| n).collect();
      let missing: Vec<Text> = wanted.difference(&have).map(|n| (*n).clone()).collect();
      if !missing.is_empty() {
        return fail::<_, E>(K::InvalidImports(md.name().clone(), missing), span);
      }
    }
    let module = md.name().clone();
    let hash = md.hash().clone();
    for (name, kind) in members {
      if wanted.as_ref().is_some_and(|w| !w.contains(&name)) {
        continue;
      }
      let fqn = FullyQualifiedName {
        module: module.clone(),
        name: name.clone(),
        hash: hash.clone(),
      };
      self.add_top_level(&name, fqn, kind.clone());
      self.scope.insert(
        name,
        Member {
          module: module.clone(),
          hash: hash.clone(),
          kind,
        },
      );
    }
    Ok(())
  }

  // Names.

  /// The de Bruijn index of the innermost local named `name`.
  fn local(&self, name: &str) -> Option<u32> {
    let index = self.locals.iter().rev().position(|n| &**n == name)?;
    Some(u32::try_from(index).unwrap_or(u32::MAX))
  }

  fn resolve_bare(&mut self, name: &Text, span: &Span) -> Res<(Name, Option<DefKind>), E> {
    let named = |kind| Name {
      text: name.clone(),
      kind,
    };
    if let Some(index) = self.local(name) {
      return Ok((named(NameKind::Bound(index)), None));
    }
    let outside = |cur: Option<&ModuleName>, m: &ModuleName| cur.is_some() && cur != Some(m);
    if let Some(m) = self.scope.get(name).cloned() {
      if outside(self.current_name(), &m.module) {
        self.deps.insert(m.module.clone());
      }
      return Ok((named(NameKind::TopLevel(m.module, m.hash)), Some(m.kind)));
    }
    if let Some((fqn, kind)) = self.env.top_level(name) {
      if self.added.contains(name) || outside(self.current_name(), &fqn.module) {
        self.deps.insert(fqn.module.clone());
      }
      return Ok((named(NameKind::TopLevel(fqn.module, fqn.hash)), Some(kind)));
    }
    let (module, implements) = self.resolve_module_name(&ModuleName::new(name.clone(), None), span)?;
    Ok((named(NameKind::ModRef(module, implements)), None))
  }

  /// A member of `module` found by its current definitions or in storage.
  fn member(&mut self, name: &Text, module: &ModuleName, span: &Span) -> Res<Option<(Name, Option<DefKind>)>, E> {
    if self.current_name() == Some(module)
      && let Some(m) = self.own.get(name)
    {
      let n = Name {
        text: name.clone(),
        kind: NameKind::TopLevel(m.module.clone(), m.hash.clone()),
      };
      return Ok(Some((n, Some(m.kind.clone()))));
    }
    let found = match self.env.lookup_module_data(module, span)? {
      None => None,
      Some(ModuleData::Module(m)) => m
        .defs
        .iter()
        .find(|d| d.name() == &**name)
        .map(|d| (m.hash.clone(), d.kind())),
      Some(ModuleData::Interface(i)) => i
        .defs
        .iter()
        .find(|d| d.name() == &**name)
        .and_then(IfDef::kind)
        .map(|k| (i.hash.clone(), k)),
    };
    Ok(found.map(|(hash, kind)| {
      self.deps.insert(module.clone());
      let n = Name {
        text: name.clone(),
        kind: NameKind::TopLevel(module.clone(), hash),
      };
      (n, Some(kind))
    }))
  }

  /// `resolveQualified`: `a.b` as a member of `a`, as module `b` in
  /// namespace `a`, then as a member of `a` in the active namespace. Only
  /// the second reading takes `a` as a namespace, so only it is bound.
  fn resolve_qualified(
    &mut self,
    q: &QualifiedName,
    head: Option<Head>,
    span: &Span,
  ) -> Res<(Name, Option<DefKind>), E> {
    let missing = || K::NoSuchModuleMember(q.module.clone(), q.name.clone());
    if let Some(found) = self.member(&q.name, &q.module, span)? {
      return Ok(found);
    }
    if q.module.namespace.is_some() {
      return fail::<_, E>(missing(), span);
    }
    let home = NamespaceName(q.module.name.clone());
    let target = self.env.binding().and_then(|b| b.target(&home)).cloned();
    let as_module = ModuleName::new(q.name.clone(), Some(target.clone().unwrap_or(home)));
    match self.env.lookup_module(&as_module, span)? {
      Some(ModuleData::Module(m)) => {
        if let (Some(target), Some(head)) = (target, head) {
          self.rebound.push(Rebound {
            start: head.start,
            end: head.end,
            text: target.0,
          });
        }
        let n = Name {
          text: q.name.clone(),
          kind: NameKind::ModRef(as_module, m.implements.clone()),
        };
        return Ok((n, None));
      },
      Some(ModuleData::Interface(_)) => return fail::<_, E>(K::ExpectedModule(as_module), span),
      None => {},
    }
    if let Some(ns) = self.env.namespace() {
      let namespaced = ModuleName::new(q.module.name.clone(), Some(ns));
      if let Some(found) = self.member(&q.name, &namespaced, span)? {
        return Ok(found);
      }
    }
    fail::<_, E>(missing(), span)
  }

  /// `x::f`: `x` must be a local; any other binding in scope is invalid.
  fn resolve_dynamic(&mut self, name: &Text, member: &Text, span: &Span) -> Res<Name, E> {
    if let Some(index) = self.local(name) {
      return Ok(Name {
        text: name.clone(),
        kind: NameKind::Dynamic {
          member: member.clone(),
          index,
        },
      });
    }
    let bound = self.scope.contains_key(name) || (!self.added.contains(name) && self.env.top_level(name).is_some());
    if bound {
      fail::<_, E>(
        K::InvalidDynamicInvoke {
          name: name.clone(),
          member: member.clone(),
        },
        span,
      )
    } else {
      fail::<_, E>(K::UnboundTermVariable(name.clone()), span)
    }
  }

  fn resolve_name(&mut self, n: &PName, span: &Span) -> Res<(Name, Option<DefKind>), E> {
    match n {
      PName::Bare(b) => self.resolve_bare(b, span),
      PName::Qualified(q, head) => self.resolve_qualified(q, *head, span),
      PName::Dynamic { name, member } => Ok((self.resolve_dynamic(name, member, span)?, None)),
    }
  }

  // Types.

  fn resolve_schema(&mut self, n: &TyName, span: &Span) -> Res<Schema, E> {
    match n {
      TyName::Bare(b) => match self.resolve_bare(b, span)?.1 {
        Some(DefKind::Schema(s)) => Ok(s),
        Some(_) => fail::<_, E>(K::InvalidDefInSchemaPosition(b.clone()), span),
        None => fail::<_, E>(K::UnboundTypeVariable(b.clone()), span),
      },
      TyName::Qualified(q, head) => match self.resolve_qualified(q, *head, span)?.1 {
        Some(DefKind::Schema(s)) => Ok(s),
        _ => fail::<_, E>(K::InvalidDefInSchemaPosition(q.name.clone()), span),
      },
    }
  }

  fn ty(&mut self, t: &SType, span: &Span) -> Res<Type, E> {
    Ok(match t {
      SType::Prim(p) => Type::Prim(*p),
      SType::List(t) => Type::List(Box::new(self.ty(t, span)?)),
      SType::AnyList => Type::AnyList,
      SType::AnyObject => Type::AnyObject,
      SType::Any => Type::Any,
      SType::ModRef(names) => {
        let mut set = BTreeSet::new();
        for n in names {
          set.insert(self.resolve_interface_name(n, span)?);
        }
        Type::ModRef(set)
      },
      SType::Object(n) => Type::Object(self.resolve_schema(n, span)?),
      SType::Table(n) => Type::Table(self.resolve_schema(n, span)?),
    })
  }

  fn arg(&mut self, a: &SArg, span: &Span) -> Res<Arg, E> {
    Ok(Arg {
      name: a.name.clone(),
      ty: a.ty.as_ref().map(|t| self.ty(t, span)).transpose()?,
      span: a.span.clone(),
    })
  }

  fn args(&mut self, args: &[SArg], span: &Span) -> Res<Vec<Arg>, E> {
    args.iter().map(|a| self.arg(a, span)).collect()
  }

  fn ret(&mut self, ret: Option<&SType>, span: &Span) -> Res<Option<Type>, E> {
    ret.map(|t| self.ty(t, span)).transpose()
  }

  // Terms.

  fn bind(&mut self, names: impl IntoIterator<Item = Text>) {
    self.locals.extend(names);
  }

  fn unbind(&mut self, mark: usize) {
    self.locals.truncate(mark);
  }

  fn term(&mut self, n: &Node) -> Res<ExprId, E> {
    kda_pact_syntax::stack::grow(|| self.term_inner(n))
  }

  fn term_inner(&mut self, n: &Node) -> Res<ExprId, E> {
    n.force()?;
    let span = n.span.clone();
    let expr = match &n.term {
      Term::Var(name) => {
        let (resolved, kind) = self.resolve_name(name, &span)?;
        if matches!(kind, Some(DefKind::Schema(_))) {
          return fail::<_, E>(K::InvalidDefInTermVariable(name.raw().clone()), &span);
        }
        Expr::Var(resolved)
      },
      Term::Lam(args, body) => {
        let mark = self.locals.len();
        self.bind(args.iter().map(|a| a.name.clone()));
        let body = self.term(body);
        self.unbind(mark);
        let body = body?;
        Expr::Lam {
          args: self.args(args, &span)?,
          body,
        }
      },
      Term::Let(arg, value, body) => {
        let arg = self.arg(arg, &span)?;
        let value = self.term(value)?;
        let mark = self.locals.len();
        self.bind([arg.name.clone()]);
        let body = self.term(body);
        self.unbind(mark);
        Expr::Let {
          arg,
          value,
          body: body?,
        }
      },
      Term::App(f, args) => {
        let func = self.term(f)?;
        let args = args.iter().map(|a| self.term(a)).collect::<Res<_, E>>()?;
        Expr::App { func, args }
      },
      Term::Seq(a, b) => {
        let a = self.term(a)?;
        Expr::Sequence(a, self.term(b)?)
      },
      Term::Nullary(x) => Expr::Nullary(self.term(x)?),
      Term::Form(kind, children) => {
        if *kind == FormKind::WithCapability && self.in_defcap {
          return fail::<_, E>(K::NotAllowedWithinDefcap("with-capability"), &span);
        }
        let ids = children.iter().map(|c| self.term(c)).collect::<Res<Vec<_>, E>>()?;
        let at = |i: usize| ids.get(i).copied().unwrap_or(ExprId(0));
        Expr::Form(match kind {
          FormKind::And => Form::And(at(0), at(1)),
          FormKind::Or => Form::Or(at(0), at(1)),
          FormKind::If => Form::If(at(0), at(1), at(2)),
          FormKind::EnforceOne => Form::EnforceOne(at(0), at(1)),
          FormKind::Enforce => Form::Enforce(at(0), at(1)),
          FormKind::WithCapability => Form::WithCapability(at(0), at(1)),
          FormKind::Try => Form::Try(at(0), at(1)),
          FormKind::CreateUserGuard => Form::CreateUserGuard(at(0)),
          FormKind::Error => Form::Error(at(0)),
          FormKind::Pure => Form::Pure(at(0)),
        })
      },
      Term::Builtin(b) => Expr::Builtin(*b),
      Term::Host(h) => Expr::HostNative(*h),
      Term::Const(l) => Expr::Const(l.clone()),
      Term::InvalidNumber(_) => unreachable!("forcing an invalid number literal aborts"),
      Term::List(items) => Expr::List(items.iter().map(|x| self.term(x)).collect::<Res<_, E>>()?),
      Term::Object(fields) => Expr::Object(
        fields
          .iter()
          .map(|(k, x)| Ok((k.clone(), self.term(x)?)))
          .collect::<Res<_, E>>()?,
      ),
    };
    Ok(self.body.alloc(expr, span))
  }

  /// Lowers one body into its own arena.
  pub(super) fn body(&mut self, n: &Node) -> Res<Body, E> {
    let saved = std::mem::take(&mut self.body);
    let root = self.term(n);
    let mut body = std::mem::replace(&mut self.body, saved);
    body.set_root(root?);
    Ok(body)
  }

  /// A defcap's or defpact's parameters scope over its body without a
  /// lambda.
  fn with_params<T>(&mut self, args: &[SArg], f: impl FnOnce(&mut Self) -> Res<T, E>) -> Res<T, E> {
    let mark = self.locals.len();
    self.bind(args.iter().map(|a| a.name.clone()));
    let out = f(self);
    self.unbind(mark);
    out
  }

  // Definitions.

  fn spec(name: &Text, sig: &Signature, ret: Option<Type>) -> Arg {
    Arg {
      name: name.clone(),
      ty: ret,
      span: sig.spec_span.clone(),
    }
  }

  pub(super) fn defun(&mut self, d: &SDef, sig: &Signature, body: &Node) -> Res<Defun, E> {
    self.defun_with(d, sig, body, |_| {})
  }

  /// `before_body` runs between the signature and the body, where a REPL
  /// function binds its own name.
  pub(super) fn defun_with(
    &mut self,
    d: &SDef,
    sig: &Signature,
    body: &Node,
    before_body: impl FnOnce(&mut Self),
  ) -> Res<Defun, E> {
    body.force()?;
    let args = self.args(&sig.args, &d.span)?;
    let ret = self.ret(sig.ret.as_ref(), &d.span)?;
    before_body(self);
    self.in_defcap = false;
    let body = self.body(body)?;
    Ok(Defun {
      spec: Self::spec(&d.name, sig, ret),
      args,
      body,
      span: d.span.clone(),
    })
  }

  pub(super) fn defconst(&mut self, d: &SDef, spec_span: Span, ty: Option<&SType>, value: &Node) -> Res<DefConst, E> {
    value.force()?;
    let ty = self.ret(ty, &d.span)?;
    self.in_defcap = false;
    let value = self.body(value)?;
    Ok(DefConst {
      spec: Arg {
        name: d.name.clone(),
        ty,
        span: spec_span,
      },
      value: ConstValue::Term(value),
      span: d.span.clone(),
    })
  }

  fn manager(&mut self, manager: &PName, span: &Span) -> Res<FullyQualifiedName, E> {
    let (name, kind) = self.resolve_name(manager, span)?;
    let NameKind::TopLevel(module, hash) = name.kind else {
      return fail::<_, E>(K::ExpectedFreeVariable(name.text), span);
    };
    let fqn = FullyQualifiedName {
      module,
      name: name.text,
      hash,
    };
    if !self.env.flags().disable_pact51 && kind != Some(DefKind::Defun) {
      let qn = QualifiedName {
        name: fqn.name.clone(),
        module: fqn.module.clone(),
      };
      return fail::<_, E>(K::InvalidManagerFun(qn), span);
    }
    Ok(fqn)
  }

  fn defcap(&mut self, d: &SDef, sig: &Signature, body: &Node, meta: &SMeta) -> Res<DefCap, E> {
    let meta = match meta {
      SMeta::Unmanaged => CapMeta::Unmanaged,
      SMeta::Event => CapMeta::Event,
      SMeta::Auto => CapMeta::Managed(ManagedMeta::Auto),
      SMeta::Managed { index, param, manager } => CapMeta::Managed(ManagedMeta::User {
        index: *index,
        param: param.clone(),
        manager: self.manager(manager, &d.span)?,
      }),
    };
    let args = self.args(&sig.args, &d.span)?;
    let ret = self.ret(sig.ret.as_ref(), &d.span)?;
    self.in_defcap = true;
    let body = self.with_params(&sig.args, |r| r.body(body));
    self.in_defcap = false;
    Ok(DefCap {
      spec: Self::spec(&d.name, sig, ret),
      args,
      body: body?,
      meta,
      span: d.span.clone(),
    })
  }

  fn schema(&mut self, d: &SDef, fields: &BTreeMap<kda_pact_value::Field, SType>) -> Res<DefSchema, E> {
    let module = self
      .current_name()
      .cloned()
      .unwrap_or_else(|| ModuleName::new("", None));
    let mut out = BTreeMap::new();
    for (k, t) in fields {
      out.insert(k.clone(), self.ty(t, &d.span)?);
    }
    Ok(DefSchema {
      name: d.name.clone(),
      schema: Schema {
        name: QualifiedName {
          name: d.name.clone(),
          module,
        },
        fields: out,
      },
      span: d.span.clone(),
    })
  }

  fn table(&mut self, d: &SDef, schema: &PName) -> Res<DefTable, E> {
    match self.resolve_name(schema, &d.span)? {
      (_, Some(DefKind::Schema(s))) => Ok(DefTable {
        name: d.name.clone(),
        schema: s,
        span: d.span.clone(),
      }),
      (n, Some(_)) => fail::<_, E>(K::InvalidDefInSchemaPosition(n.text), &d.span),
      (_, None) => fail::<_, E>(K::UnboundTypeVariable(schema.raw().clone()), &d.span),
    }
  }

  fn defpact(&mut self, d: &SDef, sig: &Signature, steps: &[SStep]) -> Res<DefPact, E> {
    let args = self.args(&sig.args, &d.span)?;
    let ret = self.ret(sig.ret.as_ref(), &d.span)?;
    self.in_defcap = false;
    let steps = self.with_params(&sig.args, |r| {
      steps
        .iter()
        .map(|s| {
          Ok(match s {
            SStep::Step(b) => Step::Plain(r.body(b)?),
            SStep::WithRollback(b, rb) => {
              let b = r.body(b)?;
              Step::WithRollback(b, r.body(rb)?)
            },
          })
        })
        .collect::<Res<Vec<_>, E>>()
    })?;
    Ok(DefPact {
      spec: Self::spec(&d.name, sig, ret),
      args,
      steps,
      span: d.span.clone(),
    })
  }

  pub(super) fn def(&mut self, d: &SDef) -> Res<Def, E> {
    Ok(match &d.kind {
      SDefKind::Defun(sig, body) => Def::Defun(self.defun(d, sig, body)?),
      SDefKind::Const { spec_span, ty, value } => {
        Def::Const(self.defconst(d, spec_span.clone(), ty.as_ref(), value)?)
      },
      SDefKind::Cap(sig, body, meta) => Def::Cap(self.defcap(d, sig, body, meta)?),
      SDefKind::Schema(fields) => Def::Schema(self.schema(d, fields)?),
      SDefKind::Table(schema) => Def::Table(self.table(d, schema)?),
      SDefKind::Pact(sig, steps) => Def::Pact(self.defpact(d, sig, steps)?),
      SDefKind::IfDefun(_) | SDefKind::IfCap(..) | SDefKind::IfPact(_) => {
        unreachable!("interface signatures are only lowered as interface members")
      },
    })
  }

  /// `renameIfDef`: a capability's manager must be one of the interface's
  /// functions renamed before it.
  pub(super) fn if_def(&mut self, d: &SDef, functions: &BTreeSet<Text>) -> Res<IfDef, E> {
    let sig_of = |r: &mut Self, sig: &Signature| -> Res<(Vec<Arg>, Arg), E> {
      let args = r.args(&sig.args, &d.span)?;
      let ret = r.ret(sig.ret.as_ref(), &d.span)?;
      Ok((args, Self::spec(&d.name, sig, ret)))
    };
    Ok(match &d.kind {
      SDefKind::IfDefun(sig) | SDefKind::Defun(sig, _) => {
        let (args, spec) = sig_of(self, sig)?;
        IfDef::Defun(IfDefun {
          spec,
          args,
          span: d.span.clone(),
        })
      },
      SDefKind::IfPact(sig) | SDefKind::Pact(sig, _) => {
        let (args, spec) = sig_of(self, sig)?;
        IfDef::Pact(IfDefPact {
          spec,
          args,
          span: d.span.clone(),
        })
      },
      SDefKind::IfCap(sig, meta) | SDefKind::Cap(sig, _, meta) => {
        let (args, spec) = sig_of(self, sig)?;
        let meta = match meta {
          SMeta::Unmanaged => IfCapMeta::Unmanaged,
          SMeta::Event => IfCapMeta::Event,
          SMeta::Auto => IfCapMeta::Managed(None),
          SMeta::Managed { index, param, manager } => {
            let manager = manager.raw().clone();
            if !functions.contains(&manager) {
              let module = self
                .current_name()
                .cloned()
                .unwrap_or_else(|| ModuleName::new("", None));
              return fail::<_, E>(K::NoSuchModuleMember(module, manager), &d.span);
            }
            IfCapMeta::Managed(Some(IfManaged {
              index: *index,
              param: param.clone(),
              manager,
            }))
          },
        };
        IfDef::Cap(IfDefCap {
          spec,
          args,
          meta,
          span: d.span.clone(),
        })
      },
      SDefKind::Const { spec_span, ty, value } => {
        IfDef::Const(self.defconst(d, spec_span.clone(), ty.as_ref(), value)?)
      },
      SDefKind::Schema(fields) => IfDef::Schema(self.schema(d, fields)?),
      SDefKind::Table(_) => unreachable!("an interface has no tables"),
    })
  }

  /// A term outside any definition.
  pub(super) fn top_term(&mut self, n: &Node) -> Res<Body, E> {
    self.in_defcap = false;
    self.body(n)
  }
}

fn same_args(a: &[Arg], b: &[Arg]) -> bool {
  a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.name == y.name && x.ty == y.ty)
}

/// `checkImplements`: every function, capability and pact of the interface,
/// in its stored order, against the module's first definition of that name.
pub(super) fn check_implements<E: LowerEnv>(
  r: &mut Resolver<'_, E>,
  defs: &[Def],
  module: &ModuleName,
  interface: &ModuleName,
  span: &Span,
) -> Res<(), E> {
  let ModuleData::Interface(iface) = r.resolve_module_data(interface, span)? else {
    return fail::<_, E>(K::NoSuchInterface(interface.clone()), span);
  };
  let wrong = |member: &str| {
    fail::<(), E>(
      K::ImplementationError {
        module: module.clone(),
        interface: interface.clone(),
        member: Text::from(member),
      },
      span,
    )
  };
  let missing = |member: &str| {
    fail::<(), E>(
      K::NotImplemented {
        module: module.clone(),
        interface: interface.clone(),
        member: Text::from(member),
      },
      span,
    )
  };
  for member in &iface.defs {
    let find = |name: &str| defs.iter().find(|d| d.name() == name);
    match member {
      IfDef::Const(_) | IfDef::Schema(_) => {},
      IfDef::Defun(f) => match find(&f.spec.name) {
        Some(Def::Defun(d)) => {
          if !same_args(&d.args, &f.args) || d.spec.ty != f.spec.ty {
            return wrong(&d.spec.name);
          }
        },
        Some(d) => return wrong(d.name()),
        None => return missing(&f.spec.name),
      },
      IfDef::Cap(c) => match find(&c.spec.name) {
        Some(Def::Cap(d)) => {
          if !meta_matches(&d.meta, &c.meta, module) {
            return wrong(&format!(": defcap mismatch for {}", d.spec.name));
          }
          if !same_args(&d.args, &c.args) || d.spec.ty != c.spec.ty {
            return wrong(&d.spec.name);
          }
        },
        Some(d) => return wrong(d.name()),
        None => return missing(&c.spec.name),
      },
      IfDef::Pact(p) => match find(&p.spec.name) {
        Some(Def::Pact(d)) => {
          if !same_args(&d.args, &p.args) || d.spec.ty != p.spec.ty {
            return wrong(&p.spec.name);
          }
        },
        Some(_) => return wrong(&p.spec.name),
        None => return missing(&p.spec.name),
      },
    }
  }
  Ok(())
}

/// An interface's automatic `@managed` accepts any managed implementation.
fn meta_matches(module_meta: &CapMeta, iface_meta: &IfCapMeta, module: &ModuleName) -> bool {
  match (module_meta, iface_meta) {
    (CapMeta::Unmanaged, IfCapMeta::Unmanaged)
    | (CapMeta::Event, IfCapMeta::Event)
    | (CapMeta::Managed(_), IfCapMeta::Managed(None)) => true,
    (
      CapMeta::Managed(ManagedMeta::User { index, param, manager }),
      IfCapMeta::Managed(Some(IfManaged {
        index: i,
        param: p,
        manager: m,
      })),
    ) => index == i && param == p && manager.name == *m && &manager.module == module,
    _ => false,
  }
}

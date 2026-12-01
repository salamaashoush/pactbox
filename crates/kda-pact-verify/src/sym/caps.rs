//! Capabilities, guards, keysets, principals and message data.

use kda_pact_ir::{CapMeta, Def, Expr, ExprId, ManagedMeta, NameKind, Span};
use kda_pact_value::{ModuleName, Text};

use super::value::{CapVal, Code, GuardKind, GuardVal, Locals, Part, Val, sort_of};
use super::{EnforceRecord, EventKind, Grant, ManagedUpdate, Purity, R, Sym, stop};
use crate::prop::Ty;
use crate::smt::{Sort, TermId};

/// A name for a type inside an uninterpreted function's name.
fn ty_tag(t: &Ty) -> String {
  match t {
    Ty::Int => "int".to_owned(),
    Ty::Dec => "dec".to_owned(),
    Ty::Str => "str".to_owned(),
    Ty::Bool => "bool".to_owned(),
    Ty::Time => "time".to_owned(),
    Ty::Guard => "guard".to_owned(),
    Ty::List(e) => format!("list_{}", ty_tag(e)),
    Ty::Obj(_) => sort_of(t).map_or_else(|| "obj".to_owned(), |s| crate::smt::print_sort(&s)),
    Ty::ModRef(_) => "modref".to_owned(),
  }
}

impl Sym<'_> {
  /// Structural equality of values with a sort.
  pub(crate) fn val_eq(&mut self, span: &Span, lhs: &Val, rhs: &Val) -> R<TermId> {
    Ok(match (lhs, rhs) {
      (Val::Unit, Val::Unit) => self.t.tru(),
      (Val::Obj(x), Val::Obj(y)) => {
        if !x.keys().eq(y.keys()) {
          return Ok(self.t.fls());
        }
        let mut parts = Vec::new();
        for ((_, lhs), (_, rhs)) in x.iter().zip(y) {
          parts.push(self.val_eq(span, lhs, rhs)?);
        }
        self.t.and_all(&parts)
      },
      (Val::ModRef(x), Val::ModRef(y)) => self.t.bool(x == y),
      (Val::ModName(_, x), Val::ModName(_, y)) => self.t.eq(*x, *y),
      (Val::ModName(_, x), Val::ModRef(m)) | (Val::ModRef(m), Val::ModName(_, x)) => {
        let y = self.t.str(&m.to_string());
        self.t.eq(*x, y)
      },
      (Val::Cap(x), Val::Cap(y)) => match self.cap_eq(span, x, y)? {
        Some(t) => t,
        None => self.t.fls(),
      },
      (Val::Msg { .. }, other) | (other, Val::Msg { .. }) => {
        let Some(ty) = other.ty() else {
          return stop(span, "comparing a message value");
        };
        let (x, y) = if matches!(lhs, Val::Msg { .. }) {
          (self.coerce(span, lhs.clone(), &ty)?, rhs.clone())
        } else {
          (lhs.clone(), self.coerce(span, rhs.clone(), &ty)?)
        };
        return self.val_eq(span, &x, &y);
      },
      _ => match (lhs.ty(), rhs.ty(), lhs.term(), rhs.term()) {
        (Some(ta), Some(tb), Some(x), Some(y)) if ta == tb => self.t.eq(x, y),
        (Some(_), Some(_), _, _) => self.t.fls(),
        _ => return stop(span, "comparing values that are not data"),
      },
    })
  }

  fn cap_eq(&mut self, span: &Span, a: &CapVal, b: &CapVal) -> R<Option<TermId>> {
    if a.module != b.module || a.name != b.name || a.args.len() != b.args.len() {
      return Ok(None);
    }
    let mut parts = Vec::new();
    for (x, y) in a.args.iter().zip(&b.args) {
      parts.push(self.val_eq(span, x, y)?);
    }
    Ok(Some(self.t.and_all(&parts)))
  }

  fn arg_terms(span: &Span, args: &[Val]) -> R<(Vec<TermId>, Vec<Sort>, String)> {
    let mut terms = Vec::new();
    let mut sorts = Vec::new();
    let mut tags = Vec::new();
    for a in args {
      let (Some(ty), Some(t)) = (a.ty(), a.term()) else {
        return stop(span, "a capability or guard argument that is not a simple value");
      };
      let Some(s) = sort_of(&ty) else {
        return stop(span, "an object as a capability or guard argument");
      };
      tags.push(ty_tag(&ty));
      terms.push(t);
      sorts.push(s);
    }
    Ok((terms, sorts, tags.join("_")))
  }

  /// Whether the token is granted here: by an enclosing acquisition, or by
  /// a caller when the code requires it without acquiring it.
  pub(crate) fn is_granted(&mut self, span: &Span, token: &CapVal) -> R<TermId> {
    let mut parts = Vec::new();
    let grants: Vec<Grant> = self
      .st
      .grants
      .iter()
      .chain(self.st.composing.iter().flatten())
      .cloned()
      .collect();
    for g in grants {
      if let Some(eq) = self.cap_eq(span, &g.cap, token)? {
        parts.push(self.t.and(g.cond, eq));
      }
    }
    if self.assumed.contains(&(token.module.clone(), token.name.clone())) {
      parts.push(self.granted0(span, token)?);
    }
    Ok(self.t.or_all(&parts))
  }

  fn granted0(&mut self, span: &Span, token: &CapVal) -> R<TermId> {
    let (terms, sorts, tag) = Self::arg_terms(span, &token.args)?;
    let name = crate::smt::term::sanitize(&format!("granted__{}.{}__{tag}", token.module, token.name));
    let f = self.t.declare(&self.tx_name(&name), sorts, Sort::Bool);
    let app = self.t.app(f, terms);
    if self.in_lambda == 0 && !self.t.is_open(app) && !self.inputs.granted.iter().any(|g| g.4 == app) {
      self.inputs.granted.push((
        self.tx,
        token.module.clone(),
        token.name.clone(),
        token.args.clone(),
        app,
      ));
    }
    Ok(app)
  }

  fn has_grants_for(&self, token: &CapVal) -> bool {
    self
      .st
      .grants
      .iter()
      .chain(self.st.composing.iter().flatten())
      .any(|g| g.cap.module == token.module && g.cap.name == token.name)
  }

  pub(crate) fn require_capability(&mut self, span: &Span, token: &CapVal) -> R<Val> {
    let key = (token.module.clone(), token.name.clone());
    if !self.has_grants_for(token) && !self.assumed.contains(&key) {
      self.unenclosed.insert(key);
    }
    if !self.has_grants_for(token) {
      self.warn(
        span,
        format!(
          "Direct execution restricted by capability {}.{}",
          token.module, token.name
        ),
      );
    }
    let granted = self.is_granted(span, token)?;
    self.event(EventKind::RequireCap {
      name: format!("{}.{}", token.module, token.name),
      granted,
    });
    let ng = self.t.not(granted);
    self.fail_if(ng, false);
    Ok(Val::Bool(self.t.tru()))
  }

  pub(crate) fn with_capability(
    &mut self,
    span: &Span,
    token: CapVal,
    body: impl FnOnce(&mut Self) -> R<Val>,
  ) -> R<Val> {
    if self.st.in_cap {
      self.fail(true);
      return Ok(Val::Unit);
    }
    if token.module != self.current_module() {
      self.fail(true);
      return Ok(Val::Unit);
    }
    let granted = self.is_granted(span, &token)?;
    let ng = self.t.not(granted);
    let saved = self.st.path;
    self.st.path = self.t.and(saved, ng);
    let composed = self.acquire(span, &token);
    self.st.path = saved;
    let composed = composed?;
    let before = self.st.grants.len();
    let tru = self.t.tru();
    self.st.grants.push(Grant { cap: token, cond: tru });
    for mut g in composed {
      g.cond = self.t.and(g.cond, ng);
      self.st.grants.push(g);
    }
    let r = body(self);
    self.st.grants.truncate(before);
    r
  }

  pub(crate) fn compose_capability(&mut self, span: &Span, token: CapVal) -> R<Val> {
    if !self.st.in_cap || self.st.composing.is_empty() {
      self.fail(true);
      return Ok(Val::Bool(self.t.tru()));
    }
    let granted = self.is_granted(span, &token)?;
    let ng = self.t.not(granted);
    let saved = self.st.path;
    self.st.path = self.t.and(saved, ng);
    let composed = self.acquire(span, &token);
    self.st.path = saved;
    let composed = composed?;
    let tru = self.t.tru();
    if let Some(frame) = self.st.composing.last_mut() {
      frame.push(Grant { cap: token, cond: tru });
      for mut g in composed {
        g.cond = self.t.and(g.cond, ng);
        frame.push(g);
      }
    }
    Ok(Val::Bool(self.t.tru()))
  }

  /// Evaluates the defcap and its managed accounting; returns what it
  /// composed.
  fn acquire(&mut self, span: &Span, token: &CapVal) -> R<Vec<Grant>> {
    let Some((m, i)) = self.world.def(&token.module, &token.name) else {
      return stop(
        span,
        format!("capability {}.{} is not loaded", token.module, token.name),
      );
    };
    let Def::Cap(cap) = &m.defs[i] else {
      return stop(span, format!("{} is not a capability", token.name));
    };
    let named: Vec<(Text, Val)> = cap
      .args
      .iter()
      .map(|a| a.name.clone())
      .zip(token.args.iter().cloned())
      .collect();
    self.event(EventKind::Enter {
      what: "capability",
      name: format!("{}.{}", token.module, token.name),
      args: named,
    });
    let managed = match &cap.meta {
      CapMeta::Managed(ManagedMeta::Auto) => {
        self.auto_managed(span, token)?;
        None
      },
      CapMeta::Managed(ManagedMeta::User { index, manager, .. }) => Some((
        self.user_managed(span, token, *index as usize)?,
        *index as usize,
        manager.clone(),
      )),
      CapMeta::Event | CapMeta::Unmanaged => None,
    };
    let code = Code {
      module: m.clone(),
      def: i,
      part: Part::Main,
    };
    let root = cap.body.root();
    let (in_cap, depth) = (self.st.in_cap, self.st.depth);
    self.st.in_cap = true;
    self.st.depth += 1;
    self.st.composing.push(Vec::new());
    self.st.modules.push(token.module.clone());
    let scoped = match &managed {
      Some(((_, _, Some(installed)), index, _)) => {
        let mut args = token.args.clone();
        args[*index] = installed.clone();
        CapVal {
          module: token.module.clone(),
          name: token.name.clone(),
          args,
        }
      },
      _ => token.clone(),
    };
    self.st.evaluating.push(scoped);
    let r = self.eval(&code, root, &Locals::default().extend(token.args.iter().cloned()));
    self.st.evaluating.pop();
    self.st.modules.pop();
    let composed = self.st.composing.pop().unwrap_or_default();
    self.st.in_cap = in_cap;
    self.st.depth = depth;
    r?;
    if let Some(((current, filtered, _), index, manager)) = managed {
      let requested = token.args[index].clone();
      self.st.modules.push(token.module.clone());
      let new = self.call(span, &manager.module, &manager.name, vec![current, requested]);
      self.st.modules.pop();
      let new = new?;
      let guard = self.guard();
      self.st.managed.push(ManagedUpdate {
        module: token.module.clone(),
        name: token.name.clone(),
        filtered,
        amount: Some(new),
        guard,
      });
    }
    Ok(composed)
  }

  /// Whether an earlier installation or use in this transaction matches.
  fn prior_managed(&mut self, span: &Span, module: &ModuleName, name: &str, filtered: &[Val]) -> R<TermId> {
    let updates: Vec<ManagedUpdate> = self
      .st
      .managed
      .iter()
      .filter(|u| &u.module == module && *u.name == *name && u.filtered.len() == filtered.len())
      .cloned()
      .collect();
    let mut parts = Vec::new();
    for u in updates {
      let mut eqs = vec![u.guard];
      for (a, b) in u.filtered.iter().zip(filtered) {
        eqs.push(self.val_eq(span, a, b)?);
      }
      parts.push(self.t.and_all(&eqs));
    }
    Ok(self.t.or_all(&parts))
  }

  fn installed0(
    &mut self,
    span: &Span,
    module: &ModuleName,
    name: &str,
    filtered: &[Val],
    amount: Option<&Ty>,
  ) -> R<(TermId, Option<Val>)> {
    let (terms, sorts, tag) = Self::arg_terms(span, filtered)?;
    let base = crate::smt::term::sanitize(&format!("installed__{module}.{name}__{tag}"));
    let f = self.t.declare(&self.tx_name(&base), sorts.clone(), Sort::Bool);
    let installed = self.t.app(f, terms.clone());
    let amount = match amount {
      Some(ty) => {
        let Some(s) = sort_of(ty) else {
          return stop(span, "a managed capability over an object");
        };
        let base = crate::smt::term::sanitize(&format!("amount__{module}.{name}__{tag}"));
        let f = self.t.declare(&self.tx_name(&base), sorts, s);
        Some(Val::of(ty, self.t.app(f, terms)))
      },
      None => None,
    };
    if !self.inputs.installed.iter().any(|i| i.0 == self.tx && i.4 == installed) {
      self.inputs.installed.push((
        self.tx,
        module.clone(),
        Text::from(name),
        filtered.to_vec(),
        installed,
        amount.clone(),
      ));
    }
    Ok((installed, amount))
  }

  fn auto_managed(&mut self, span: &Span, token: &CapVal) -> R<()> {
    let used = self.prior_managed(span, &token.module, &token.name, &token.args)?;
    let unknown: Vec<TermId> = self.st.unknown_calls.iter().map(|(c, _)| *c).collect();
    let unknown = self.t.or_all(&unknown);
    let by_unknown = self.t.fresh(&format!("{}__used", token.name), Sort::Bool);
    let by_unknown = self.t.and(unknown, by_unknown);
    let used = self.t.or(used, by_unknown);
    let (installed, _) = self.installed0(span, &token.module, &token.name, &token.args, None)?;
    let ok = self.t.or(installed, used);
    let not_installed = self.t.not(ok);
    self.fail_if(not_installed, true);
    self.fail_if(used, false);
    let guard = self.guard();
    self.st.managed.push(ManagedUpdate {
      module: token.module.clone(),
      name: token.name.clone(),
      filtered: token.args.clone(),
      amount: None,
      guard,
    });
    Ok(())
  }

  /// The managed amount in force for the token (failing if none is
  /// installed) and the token's other arguments.
  fn user_managed(&mut self, span: &Span, token: &CapVal, index: usize) -> R<(Val, Vec<Val>, Option<Val>)> {
    let Some(requested) = token.args.get(index) else {
      return stop(span, "a managed parameter out of range");
    };
    let Some(ty) = requested.ty() else {
      return stop(span, "a managed parameter that is not data");
    };
    let filtered: Vec<Val> = token
      .args
      .iter()
      .enumerate()
      .filter(|(i, _)| *i != index)
      .map(|(_, v)| v.clone())
      .collect();
    let prior = self.prior_managed(span, &token.module, &token.name, &filtered)?;
    let (installed, amount0) = self.installed0(span, &token.module, &token.name, &filtered, Some(&ty))?;
    let ok = self.t.or(installed, prior);
    let not_installed = self.t.not(ok);
    self.fail_if(not_installed, true);
    let installed_amount = amount0.clone();
    let mut current = amount0.unwrap_or(Val::Unit);
    // A module no model knows may have used the capability since.
    let unknown: Vec<TermId> = self.st.unknown_calls.iter().map(|(c, _)| *c).collect();
    let unknown = self.t.or_all(&unknown);
    if self.t.as_bool(unknown) != Some(false)
      && let Some(t) = current.ty()
      && let Some(fresh) = Val::fresh(&mut self.t, &format!("{}__remaining", token.name), &t)
    {
      current = self.merge(span, unknown, fresh, current)?;
    }
    let updates: Vec<ManagedUpdate> = self
      .st
      .managed
      .iter()
      .filter(|u| u.module == token.module && u.name == token.name && u.filtered.len() == filtered.len())
      .cloned()
      .collect();
    for u in updates {
      let Some(amount) = u.amount else { continue };
      let mut eqs = vec![u.guard];
      for (a, b) in u.filtered.iter().zip(&filtered) {
        eqs.push(self.val_eq(span, a, b)?);
      }
      let c = self.t.and_all(&eqs);
      current = self.merge(span, c, amount, current)?;
    }
    Ok((current, filtered, installed_amount))
  }

  pub(crate) fn install_capability(&mut self, span: &Span, token: &CapVal) -> R<Val> {
    let Some((m, i)) = self.world.def(&token.module, &token.name) else {
      return stop(
        span,
        format!("capability {}.{} is not loaded", token.module, token.name),
      );
    };
    let Def::Cap(cap) = &m.defs[i] else {
      return stop(span, format!("{} is not a capability", token.name));
    };
    let (filtered, amount) = match &cap.meta {
      CapMeta::Managed(ManagedMeta::User { index, .. }) => {
        let index = *index as usize;
        let filtered: Vec<Val> = token
          .args
          .iter()
          .enumerate()
          .filter(|(i, _)| *i != index)
          .map(|(_, v)| v.clone())
          .collect();
        (filtered, token.args.get(index).cloned())
      },
      CapMeta::Managed(ManagedMeta::Auto) => (token.args.clone(), None),
      CapMeta::Event | CapMeta::Unmanaged => {
        self.fail(true);
        return Ok(Val::Str(self.t.str("Installed capability")));
      },
    };
    let prior = self.prior_managed(span, &token.module, &token.name, &filtered)?;
    self.fail_if(prior, true);
    let guard = self.guard();
    self.st.autonomous = self.t.or(self.st.autonomous, guard);
    self.st.managed.push(ManagedUpdate {
      module: token.module.clone(),
      name: token.name.clone(),
      filtered,
      amount: amount.or(Some(Val::Unit)),
      guard,
    });
    Ok(Val::Str(self.t.str("Installed capability")))
  }

  pub(crate) fn emit_event(&mut self, token: &CapVal) -> Val {
    if token.module != self.current_module() {
      self.fail(true);
    }
    match self
      .world
      .def(&token.module, &token.name)
      .map(|(m, i)| m.defs[i].clone())
    {
      Some(Def::Cap(c)) if c.meta != CapMeta::Unmanaged => {},
      _ => self.fail(true),
    }
    Val::Bool(self.t.tru())
  }

  // Guards.

  pub(crate) fn passes(&mut self, g: TermId) -> TermId {
    let f = self.t.declare(&self.tx_name("passes"), vec![Sort::Guard], Sort::Bool);
    let app = self.t.app(f, vec![g]);
    if self.in_lambda == 0 && !self.t.is_open(g) && !self.inputs.passes.iter().any(|p| p.2 == app) {
      self.inputs.passes.push((self.tx, g, app));
    }
    app
  }

  /// The keyset registered under a name, and whether one is.
  pub(crate) fn registry(&mut self, name: TermId) -> (TermId, TermId) {
    let f = self.t.declare(&self.tx_name("keyset"), vec![Sort::Str], Sort::Guard);
    let d = self
      .t
      .declare(&self.tx_name("keyset_defined"), vec![Sort::Str], Sort::Bool);
    let g = self.t.app(f, vec![name]);
    let defined = self.t.app(d, vec![name]);
    if self.in_lambda == 0
      && !self.t.is_open(name)
      && !self.inputs.keysets.iter().any(|k| k.0 == self.tx && k.1 == name)
    {
      self.inputs.keysets.push((self.tx, name, defined, g));
    }
    (g, defined)
  }

  /// Whether a guard passes at this enforcement. A keyset passes as its
  /// signers' scopes and the capabilities in force allow, monotonically: in
  /// a defcap only signatures scoped to the capabilities being evaluated
  /// count, elsewhere those scoped to any granted one, and signatures with
  /// no scope count until code installs a managed capability itself.
  /// Another guard (a user guard) may pass or fail at each enforcement on
  /// its own. Models where a single key, unscoped or scoped to some of the
  /// capabilities in force, explains every outcome are preferred, as replay
  /// builds those.
  pub(crate) fn site_passes(&mut self, span: &Span, g: TermId, keyset: bool) -> TermId {
    let base = self.passes(g);
    let scope: Vec<(TermId, CapVal)> = if self.st.evaluating.is_empty() {
      self
        .st
        .grants
        .iter()
        .chain(self.st.composing.iter().flatten())
        .map(|g| (g.cond, g.cap.clone()))
        .collect()
    } else {
      let tru = self.t.tru();
      self.st.evaluating.iter().map(|c| (tru, c.clone())).collect()
    };
    let caller = self.st.evaluating.is_empty() && !self.assumed.is_empty();
    let autonomous = self.st.autonomous;
    let trivial = scope.is_empty() && !caller && self.t.as_bool(autonomous) == Some(false);
    if trivial && keyset {
      return base;
    }
    let unscoped = self.t.not(autonomous);
    let mut parts = vec![self.t.and(unscoped, base)];
    for (cond, token) in &scope {
      let Ok((mut terms, mut sorts, tag)) = Self::arg_terms(span, &token.args) else {
        continue;
      };
      terms.insert(0, g);
      sorts.insert(0, Sort::Guard);
      let name = crate::smt::term::sanitize(&format!("scoped__{}.{}__{tag}", token.module, token.name));
      let f = self.t.declare(&self.tx_name(&name), sorts, Sort::Bool);
      let signed = self.t.app(f, terms);
      parts.push(self.t.and(*cond, signed));
    }
    if caller {
      let f = self
        .t
        .declare(&self.tx_name("caller_scoped"), vec![Sort::Guard], Sort::Bool);
      parts.push(self.t.app(f, vec![g]));
    }
    let single_key = self.t.or_all(&parts);
    if self.in_lambda > 0 || self.t.is_open(g) {
      if keyset {
        return single_key;
      }
      self.lambda_sites += 1;
      let name = format!("passes_lambda_{}", self.lambda_sites);
      let f = self.t.declare(&self.tx_name(&name), vec![Sort::Guard], Sort::Bool);
      return self.t.app(f, vec![g]);
    }
    let p = self.t.fresh(&self.tx_name("passes_at"), Sort::Bool);
    if keyset {
      let floor = self.t.and(unscoped, base);
      let monotone = self.t.implies(floor, p);
      self.assumptions.push(monotone);
    }
    let explained = self.t.eq(p, single_key);
    self.prefer.push(explained);
    self.inputs.sites.push(super::Site {
      tx: self.tx,
      guard: g,
      passes: p,
      scope,
      unscoped,
      caller,
    });
    p
  }

  pub(crate) fn enforce_keyset_name(&mut self, span: &Span, name: TermId) -> Val {
    let (g, defined) = self.registry(name);
    let nd = self.t.not(defined);
    self.fail_if(nd, true);
    let passes = self.site_passes(span, g, true);
    if self.in_lambda > 0 {
      self.enforced_unrecorded = true;
    } else {
      let what = match self.t.as_str(name) {
        Some(n) => format!("guard named '{n}"),
        None => "guard named by a string".to_owned(),
      };
      self.event(EventKind::Guard { what, passes });
    }
    let np = self.t.not(passes);
    self.fail_if(np, false);
    Val::Bool(self.t.tru())
  }

  pub(crate) fn enforce_guard(&mut self, span: &Span, g: &GuardVal) -> R<Val> {
    let guard = self.guard();
    if self.in_lambda > 0 {
      self.enforced_unrecorded = true;
    } else {
      self.enforced.push(EnforceRecord {
        guard,
        prov: g.prov.clone(),
      });
    }
    match &g.kind {
      GuardKind::User { module, name, args } => {
        let saved = self.st.purity;
        self.st.purity = Purity::ReadOnly;
        let r = self.call(span, module, name, args.clone());
        self.st.purity = saved;
        r?;
      },
      GuardKind::Capability(cap) => {
        let passes = self.is_granted(span, cap)?;
        self.event(EventKind::Guard {
          what: format!("capability guard for {}.{}", cap.module, cap.name),
          passes,
        });
        let np = self.t.not(passes);
        self.fail_if(np, false);
      },
      GuardKind::KeysetRef(name) => {
        let name = *name;
        self.enforce_keyset_name(span, name);
      },
      GuardKind::Module(module) => {
        // The VM passes a module guard whenever the module is on the call
        // stack, and acquires the module's admin otherwise.
        if !self.st.modules.contains(module) {
          match self.world.module(module).map(|m| m.governance.clone()) {
            Some(kda_pact_ir::Governance::KeySet(ks)) => {
              let name = self.t.str(&ks.to_string());
              self.enforce_keyset_name(span, name);
            },
            _ => return stop(span, "enforcing the guard of a module governed by a capability"),
          }
        }
      },
      GuardKind::Opaque => {
        let passes = self.site_passes(span, g.term, false);
        let what = if g.prov.is_empty() {
          "guard".to_owned()
        } else {
          "guard from database".to_owned()
        };
        self.event(EventKind::Guard { what, passes });
        let np = self.t.not(passes);
        self.fail_if(np, false);
      },
    }
    Ok(Val::Bool(self.t.tru()))
  }

  pub(crate) fn keyset_ref_guard(&mut self, name: TermId) -> Val {
    let (_, defined) = self.registry(name);
    let nd = self.t.not(defined);
    self.fail_if(nd, true);
    let f = self.t.declare("keyset_ref", vec![Sort::Str], Sort::Guard);
    let term = self.t.app(f, vec![name]);
    Val::Guard(GuardVal {
      term,
      kind: GuardKind::KeysetRef(name),
      prov: Vec::new(),
    })
  }

  pub(crate) fn create_user_guard(&mut self, code: &Code, span: &Span, app: ExprId, env: &Locals) -> R<Val> {
    let body = code.body();
    let Expr::App { func, args } = body.expr(app) else {
      return stop(span, "create-user-guard of something other than a function application");
    };
    let Expr::Var(n) = body.expr(*func) else {
      return stop(span, "create-user-guard of something other than a module function");
    };
    let NameKind::TopLevel(module, _) = &n.kind else {
      return stop(span, "create-user-guard of something other than a module function");
    };
    let (module, name) = (module.clone(), n.text.clone());
    let args = args.clone();
    let mut vals = Vec::with_capacity(args.len());
    for a in args {
      vals.push(self.eval(code, a, env)?);
    }
    if !matches!(
      self
        .world
        .def(&module, &name)
        .map(|(m, i)| matches!(m.defs[i], Def::Defun(_))),
      Some(true)
    ) {
      self.fail(true);
    }
    let (terms, sorts, tag) = Self::arg_terms(span, &vals)?;
    let uf = crate::smt::term::sanitize(&format!("user_guard__{module}.{name}__{tag}"));
    let f = self.t.declare(&uf, sorts, Sort::Guard);
    let term = self.t.app(f, terms);
    Ok(Val::Guard(GuardVal {
      term,
      kind: GuardKind::User {
        module,
        name,
        args: vals,
      },
      prov: Vec::new(),
    }))
  }

  pub(crate) fn capability_guard(&mut self, span: &Span, cap: CapVal, pact: bool) -> R<Val> {
    let (mut terms, mut sorts, tag) = Self::arg_terms(span, &cap.args)?;
    if pact {
      let Some(p) = self.st.pact.as_ref().map(|p| p.id) else {
        self.fail(true);
        return Ok(Val::Unit);
      };
      terms.push(p);
      sorts.push(Sort::Str);
    }
    let uf = crate::smt::term::sanitize(&format!(
      "cap_guard{}__{}.{}__{tag}",
      if pact { "_pact" } else { "" },
      cap.module,
      cap.name
    ));
    let f = self.t.declare(&uf, sorts, Sort::Guard);
    let term = self.t.app(f, terms);
    if pact {
      return Ok(Val::Guard(GuardVal {
        term,
        kind: GuardKind::Opaque,
        prov: Vec::new(),
      }));
    }
    Ok(Val::Guard(GuardVal {
      term,
      kind: GuardKind::Capability(cap),
      prov: Vec::new(),
    }))
  }

  pub(crate) fn principal(&mut self, g: &GuardVal) -> TermId {
    if let GuardKind::KeysetRef(name) = g.kind {
      let r = self.t.str("r:");
      return self.t.str_concat(r, name);
    }
    let f = self.t.declare("principal", vec![Sort::Guard], Sort::Str);
    let p = self.t.app(f, vec![g.term]);
    if !self.inputs.guard_texts.iter().any(|(_, x)| *x == p) {
      self.inputs.guard_texts.push((g.term, p));
      let shapes: Vec<TermId> = ["k:", "w:", "r:", "u:", "m:", "p:", "c:"]
        .iter()
        .map(|k| {
          let k = self.t.str(k);
          self.t.str_prefixof(k, p)
        })
        .collect();
      let any = self.t.or_all(&shapes);
      self.assumptions.push(any);
      let k = self.t.str("k:");
      let keyed = self.t.str_prefixof(k, p);
      let well_formed = self.t.key_principal(p);
      let key_shape = self.t.implies(keyed, well_formed);
      self.assumptions.push(key_shape);
      self.prefer.push(keyed);
    }
    p
  }

  /// `show` of a value the encoding cannot render exactly, as an
  /// uninterpreted function of it.
  pub(crate) fn shown(&mut self, v: &Val) -> Option<TermId> {
    let (ty, x) = (v.ty()?, v.term()?);
    let sort = sort_of(&ty)?;
    let name = crate::smt::term::sanitize(&format!("show__{}", crate::smt::print_sort(&sort)));
    let f = self.t.declare(&name, vec![sort], Sort::Str);
    let text = self.t.app(f, vec![x]);
    if ty == Ty::Guard && !self.inputs.guard_texts.iter().any(|(_, t)| *t == text) {
      self.inputs.guard_texts.push((x, text));
      let open = self.t.str("KeySet {keys: [");
      let close = self.t.str("],pred: keys-all}");
      let starts = self.t.str_prefixof(open, text);
      let ends = self.t.str_suffixof(close, text);
      let shaped = self.t.and(starts, ends);
      self.prefer.push(shaped);
    }
    Some(text)
  }

  // Message data.

  pub(crate) fn msg_value(&mut self, span: &Span, key: TermId, ty: &Ty) -> R<Val> {
    let Some(sort) = sort_of(ty) else {
      return stop(span, "message data of an object type");
    };
    let tag = ty_tag(ty);
    let f = self
      .t
      .declare(&self.tx_name(&format!("msg_{tag}")), vec![Sort::Str], sort);
    let h = self
      .t
      .declare(&self.tx_name(&format!("msg_has_{tag}")), vec![Sort::Str], Sort::Bool);
    let value = self.t.app(f, vec![key]);
    let has = self.t.app(h, vec![key]);
    if !self.inputs.msg.iter().any(|m| m.4 == value) {
      self.inputs.msg.push((self.tx, ty.clone(), key, has, value));
    }
    let nh = self.t.not(has);
    self.fail_if(nh, true);
    Ok(Val::of(ty, value))
  }

  pub(crate) fn read_keyset(&mut self, span: &Span, key: TermId) -> R<Val> {
    self.msg_value(span, key, &Ty::Guard)
  }
}

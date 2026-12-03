//! Symbolic evaluation of the IR with the VM's semantics.
//!
//! Nothing forks: one state is threaded through every branch of every
//! `if`, and every effect (a write, a grant, an event) is guarded by the
//! condition under which it happens, the current path and "no failure so
//! far". Failure is two booleans, user errors (which `try` and
//! `enforce-one` recover from) and the rest (which they do not), as in the
//! VM.

mod caps;
pub(crate) mod concrete;
mod db;
pub(crate) use db::column_leaves;
mod natives;
pub(crate) mod value;

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use kda_pact_ir::{Def, Expr, ExprId, Form, Literal, Module, ModuleData, Name, NameKind, Span};
use kda_pact_value::{ModuleName, Text};

use crate::prop::{Prop, Ty};
use crate::smt::{TermId, Terms};
use value::{CapVal, Closure, Code, GuardVal, Locals, Part, TableRef, Val, dec_scaled};

/// Maximum symbolic call/application depth before aborting symbolic
/// evaluation, preventing unbounded unrolling of recursive definitions or
/// self-applying lambdas from overflowing the stack.
const MAX_SYM_CALL_DEPTH: usize = 32;

/// The modules evaluation can see.
pub(crate) struct World {
  pub(crate) modules: BTreeMap<ModuleName, ModuleData>,
}

impl World {
  pub(crate) fn module(&self, name: &ModuleName) -> Option<&Arc<Module>> {
    match self.modules.get(name)? {
      ModuleData::Module(m) => Some(m),
      ModuleData::Interface(_) => None,
    }
  }

  pub(crate) fn def(&self, module: &ModuleName, name: &str) -> Option<(Arc<Module>, usize)> {
    let m = self.module(module)?;
    let i = m.defs.iter().position(|d| d.name() == name)?;
    Some((m.clone(), i))
  }
}

/// Evaluation cannot continue: the code uses something the encoding does
/// not support.
#[derive(Clone, Debug)]
pub(crate) struct Stop {
  pub(crate) span: Span,
  pub(crate) message: String,
}

pub(crate) type R<T> = Result<T, Stop>;

pub(crate) fn stop<T>(span: &Span, message: impl Into<String>) -> R<T> {
  Err(Stop {
    span: span.clone(),
    message: message.into(),
  })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purity {
  Impure,
  ReadOnly,
}

/// A table's columns and row existence as arrays keyed by row key.
#[derive(Clone, Debug)]
pub(crate) struct TableState {
  pub(crate) cols: BTreeMap<Text, TermId>,
  pub(crate) exists: TermId,
}

/// A granted capability, in force while `cond` holds.
#[derive(Clone, Debug)]
pub(crate) struct Grant {
  pub(crate) cap: CapVal,
  pub(crate) cond: TermId,
}

/// A managed capability's remaining amount after an acquisition or
/// installation in this transaction.
#[derive(Clone, Debug)]
pub(crate) struct ManagedUpdate {
  pub(crate) module: ModuleName,
  pub(crate) name: Text,
  pub(crate) filtered: Vec<Val>,
  pub(crate) amount: Option<Val>,
  pub(crate) guard: TermId,
}

#[derive(Clone, Debug)]
pub(crate) struct PactCtx {
  pub(crate) id: TermId,
  /// What this step yielded, when, and to which chain (empty for this
  /// one).
  pub(crate) yielded: Option<(TermId, Val, TermId)>,
  /// What the previous step yielded, when, and to which chain.
  pub(crate) resumable: Option<(TermId, Val, TermId)>,
  pub(crate) has_rollback: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct State {
  pub(crate) path: TermId,
  pub(crate) ok: TermId,
  pub(crate) user: TermId,
  pub(crate) fatal: TermId,
  pub(crate) db: BTreeMap<Text, TableState>,
  pub(crate) grants: Vec<Grant>,
  pub(crate) composing: Vec<Vec<Grant>>,
  pub(crate) managed: Vec<ManagedUpdate>,
  pub(crate) purity: Purity,
  pub(crate) in_cap: bool,
  /// The capabilities whose defcaps are running, outermost first: while
  /// one runs, only signatures scoped to these count.
  pub(crate) evaluating: Vec<CapVal>,
  /// When code has installed a managed capability itself, after which
  /// signatures without a scope no longer count.
  pub(crate) autonomous: TermId,
  /// Calls into modules no model knows, each with when it happened and
  /// the module that made it: after one, any other module's tables and
  /// any managed capability may have changed.
  pub(crate) unknown_calls: Vec<(TermId, ModuleName)>,
  /// Modules that made a call through a module reference still running:
  /// their functions run read-only until it returns.
  pub(crate) reentrant: Vec<ModuleName>,
  pub(crate) depth: usize,
  pub(crate) modules: Vec<ModuleName>,
  /// Currently active `(module, defun)` calls, for cycle detection.
  pub(crate) active_calls: Vec<(ModuleName, Text)>,
  /// Currently active lambda bodies `(module, def, body)`, for self-application detection.
  pub(crate) active_lambdas: Vec<(ModuleName, usize, ExprId)>,
  pub(crate) pact: Option<PactCtx>,
}

/// What a counterexample trace shows, in evaluation order.
#[derive(Clone, Debug)]
pub(crate) enum EventKind {
  Enter {
    what: &'static str,
    name: String,
    args: Vec<(Text, Val)>,
  },
  Return(Val),
  Assert {
    text: String,
    holds: TermId,
  },
  Guard {
    what: String,
    passes: TermId,
  },
  Read {
    table: Text,
    key: TermId,
    found: TermId,
    row: BTreeMap<Text, Val>,
  },
  Write {
    table: Text,
    kind: &'static str,
    key: TermId,
    ok: TermId,
    row: BTreeMap<Text, Val>,
  },
  RequireCap {
    name: String,
    granted: TermId,
  },
  Yield(Val),
  Resume,
  StepBoundary(usize),
  Rollback(usize),
}

#[derive(Clone, Debug)]
pub(crate) struct Event {
  pub(crate) kind: EventKind,
  /// When the event happens.
  pub(crate) guard: TermId,
  pub(crate) depth: usize,
}

/// A write, as the database properties see it.
#[derive(Clone, Debug)]
pub(crate) struct WriteRecord {
  pub(crate) table: Text,
  pub(crate) key: TermId,
  /// The write happened and succeeded.
  pub(crate) guard: TermId,
  /// Column, new value term, previous value term (0 for a new row).
  pub(crate) cells: Vec<(Text, TermId, TermId)>,
}

#[derive(Clone, Debug)]
pub(crate) struct ReadRecord {
  pub(crate) table: Text,
  pub(crate) key: TermId,
  pub(crate) guard: TermId,
  /// The columns the code uses; `None` for the whole row.
  pub(crate) columns: Option<Vec<Text>>,
}

/// A guard enforcement, for `row-enforced`.
#[derive(Clone, Debug)]
pub(crate) struct EnforceRecord {
  pub(crate) guard: TermId,
  pub(crate) prov: Vec<value::Provenance>,
}

/// A managed capability a transaction's signatures may install:
/// `(tx, module, name, filtered args, installed, amount)`.
pub(crate) type Installed = (usize, ModuleName, Text, Vec<Val>, TermId, Option<Val>);

/// A native applied to values the encoding cannot compute it on: an
/// uninterpreted function and failure conditions of the arguments.
#[derive(Clone, Debug)]
pub(crate) struct Abstraction {
  pub(crate) native: kda_pact_ir::Builtin,
  pub(crate) args: Vec<Val>,
  pub(crate) result: Val,
  pub(crate) fun: crate::smt::FunId,
  /// The user and other failure predicates, for a native that can fail,
  /// and their applications to the arguments.
  pub(crate) failures: Option<(crate::smt::FunId, crate::smt::FunId, TermId, TermId)>,
}

/// An enforcement of a guard: whether it passes there, and the
/// signature scope in force.
#[derive(Clone, Debug)]
pub(crate) struct Site {
  pub(crate) tx: usize,
  pub(crate) guard: TermId,
  pub(crate) passes: TermId,
  /// The capabilities in scope, each with when it is.
  pub(crate) scope: Vec<(TermId, CapVal)>,
  /// Whether signatures without a scope count.
  pub(crate) unscoped: TermId,
  /// Whether capabilities a caller granted are in scope.
  pub(crate) caller: bool,
}

/// The keys `keys` listed of a table, for replay to seed the rows the
/// transaction found.
#[derive(Clone, Debug)]
pub(crate) struct Listed {
  pub(crate) tx: usize,
  pub(crate) table: Text,
  pub(crate) keys: TermId,
  pub(crate) initial: TableState,
  pub(crate) types: BTreeMap<Text, Ty>,
}

/// Where the defpact step a step's own checks are about begins.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StepStart {
  pub(crate) writes: usize,
  pub(crate) reads: usize,
  pub(crate) enforced: usize,
  /// The step is reached: the defpact was continued to it.
  pub(crate) reached: TermId,
}

/// A row a transaction touched, as it was before.
#[derive(Clone, Debug)]
pub(crate) struct RowInput {
  pub(crate) tx: usize,
  pub(crate) table: Text,
  pub(crate) key: TermId,
  pub(crate) exists: TermId,
  pub(crate) cols: BTreeMap<Text, (Ty, TermId)>,
}

/// The inputs a counterexample assigns, for traces and replay.
#[derive(Clone, Debug, Default)]
pub(crate) struct Inputs {
  pub(crate) rows: Vec<RowInput>,
  pub(crate) args: Vec<(Text, Val)>,
  /// Per transaction, per table: the initial arrays and the keys touched.
  pub(crate) tables: Vec<BTreeMap<Text, (TableState, Vec<TermId>)>>,
  /// `(tx, kind, key, has, value)`.
  pub(crate) msg: Vec<(usize, Ty, TermId, TermId, TermId)>,
  pub(crate) chain: Vec<(usize, Text, Val)>,
  /// `(tx, name, defined, guard)`.
  pub(crate) keysets: Vec<(usize, TermId, TermId, TermId)>,
  /// `(tx, guard, passes)`: whether the guard passes with no capability
  /// in scope.
  pub(crate) passes: Vec<(usize, TermId, TermId)>,
  /// Enforcements whose outcome is not that.
  pub(crate) sites: Vec<Site>,
  pub(crate) listed: Vec<Listed>,
  /// Capabilities assumed granted by a caller:
  /// `(tx, module, name, args, granted)`.
  pub(crate) granted: Vec<(usize, ModuleName, Text, Vec<Val>, TermId)>,
  /// Managed capabilities installed by the transaction's signatures:
  /// `(tx, module, name, filtered args, installed, amount)`.
  pub(crate) installed: Vec<Installed>,
  /// Texts the code derived from guards (`create-principal`, `format`):
  /// `(guard, text)`, which replay matches when it builds the guard.
  pub(crate) guard_texts: Vec<(TermId, TermId)>,
  /// Defpact cancellations: `(step, cancelled)`.
  pub(crate) cancels: Vec<(usize, TermId)>,
  pub(crate) pact_id: Option<TermId>,
}

pub(crate) struct Sym<'w> {
  pub(crate) t: Terms,
  pub(crate) world: &'w World,
  pub(crate) target: ModuleName,
  pub(crate) st: State,
  pub(crate) events: Vec<Event>,
  pub(crate) writes: Vec<WriteRecord>,
  pub(crate) reads: Vec<ReadRecord>,
  pub(crate) enforced: Vec<EnforceRecord>,
  pub(crate) warnings: Vec<(Span, String)>,
  /// Facts every check may assume: invariants of rows as they were before
  /// the transaction, metadata ranges.
  pub(crate) assumptions: Vec<TermId>,
  /// What makes a counterexample one replay can build (a guard whose
  /// principal or rendering names a key), tried before any counterexample
  /// is accepted.
  pub(crate) prefer: Vec<TermId>,
  /// Per invariant (table, index): what each write must maintain.
  pub(crate) inv_goals: BTreeMap<(Text, usize), Vec<TermId>>,
  pub(crate) invariants: &'w BTreeMap<Text, Vec<Prop>>,
  pub(crate) inputs: Inputs,
  pub(crate) abstractions: Vec<Abstraction>,
  pub(crate) step_start: Option<StepStart>,
  /// Rows were read at keys no model names (under a quantifier).
  pub(crate) reads_unrecorded: bool,
  /// Rows were written inside a loop over a list of unknown length.
  pub(crate) writes_unrecorded: bool,
  /// Guards or keysets were enforced inside a loop over a list of unknown length.
  pub(crate) enforced_unrecorded: bool,
  /// Nesting depth inside `map`/`filter`/`fold`/`select`/`fold-db` lambda evaluation.
  pub(crate) in_lambda: usize,
  /// Tables written during the current lambda evaluation.
  pub(crate) lambda_writes: BTreeSet<Text>,
  /// Invariant obligations `(table, index, goal)` emitted by writes inside a lambda.
  pub(crate) lambda_inv_goals: Vec<(Text, usize, TermId)>,
  /// Counter for per-site opaque guard functions inside lambdas.
  pub(crate) lambda_sites: usize,
  /// Capabilities a caller may already have granted: those the code
  /// requires without acquiring them first.
  pub(crate) assumed: BTreeSet<(ModuleName, Text)>,
  pub(crate) unenclosed: BTreeSet<(ModuleName, Text)>,
  pub(crate) tx: usize,
  /// How many `try` or `enforce-one` bodies enclose the code.
  pub(crate) isolation: usize,
  /// Row existence as the previous transaction (defpact step) left it.
  pub(crate) prev_exists: BTreeMap<Text, TermId>,
  /// The transaction's own uninterpreted functions, renamed per defpact
  /// step: guard outcomes, message data, chain data, keysets.
  pub(crate) tx_suffix: String,
}

impl<'w> Sym<'w> {
  pub(crate) fn new(
    world: &'w World,
    target: ModuleName,
    invariants: &'w BTreeMap<Text, Vec<Prop>>,
    assumed: BTreeSet<(ModuleName, Text)>,
  ) -> Self {
    let mut t = Terms::default();
    let tru = t.tru();
    let fls = t.fls();
    Self {
      t,
      world,
      target: target.clone(),
      st: State {
        path: tru,
        ok: tru,
        user: fls,
        fatal: fls,
        db: BTreeMap::new(),
        grants: Vec::new(),
        composing: Vec::new(),
        managed: Vec::new(),
        purity: Purity::Impure,
        in_cap: false,
        evaluating: Vec::new(),
        autonomous: fls,
        unknown_calls: Vec::new(),
        reentrant: Vec::new(),
        depth: 0,
        modules: vec![target],
        active_calls: Vec::new(),
        active_lambdas: Vec::new(),
        pact: None,
      },
      events: Vec::new(),
      writes: Vec::new(),
      reads: Vec::new(),
      enforced: Vec::new(),
      warnings: Vec::new(),
      assumptions: Vec::new(),
      prefer: Vec::new(),
      inv_goals: BTreeMap::new(),
      invariants,
      inputs: Inputs {
        tables: vec![BTreeMap::new()],
        ..Inputs::default()
      },
      abstractions: Vec::new(),
      step_start: None,
      reads_unrecorded: false,
      writes_unrecorded: false,
      enforced_unrecorded: false,
      in_lambda: 0,
      lambda_writes: BTreeSet::new(),
      lambda_inv_goals: Vec::new(),
      lambda_sites: 0,
      assumed,
      unenclosed: BTreeSet::new(),
      tx: 0,
      isolation: 0,
      prev_exists: BTreeMap::new(),
      tx_suffix: String::new(),
    }
  }

  /// When an effect here happens: on the path, with no failure before it.
  pub(crate) fn guard(&mut self) -> TermId {
    self.t.and(self.st.path, self.st.ok)
  }

  /// Fails when `cond` holds here; `fatal` failures are those `try` does
  /// not recover from.
  pub(crate) fn fail_if(&mut self, cond: TermId, fatal: bool) {
    let here = self.t.and(self.st.path, cond);
    let first = self.t.and(here, self.st.ok);
    if fatal {
      self.st.fatal = self.t.or(self.st.fatal, first);
    } else {
      self.st.user = self.t.or(self.st.user, first);
    }
    let not_here = self.t.not(here);
    self.st.ok = self.t.and(self.st.ok, not_here);
  }

  pub(crate) fn fail(&mut self, fatal: bool) {
    let tru = self.t.tru();
    self.fail_if(tru, fatal);
  }

  pub(crate) fn event(&mut self, kind: EventKind) {
    let guard = self.guard();
    self.events.push(Event {
      kind,
      guard,
      depth: self.st.depth,
    });
  }

  pub(crate) fn warn(&mut self, span: &Span, text: String) {
    if !self.warnings.iter().any(|(s, t)| s == span && *t == text) {
      self.warnings.push((span.clone(), text));
    }
  }

  /// A per-transaction uninterpreted function name.
  pub(crate) fn tx_name(&self, base: &str) -> String {
    format!("{base}{}", self.tx_suffix)
  }

  pub(crate) fn current_module(&self) -> ModuleName {
    self.st.modules.last().cloned().unwrap_or_else(|| self.target.clone())
  }

  pub(crate) fn eval(&mut self, code: &Code, e: ExprId, env: &Locals) -> R<Val> {
    kda_pact_syntax::stack::grow(|| self.eval_inner(code, e, env))
  }

  fn eval_inner(&mut self, code: &Code, e: ExprId, env: &Locals) -> R<Val> {
    let body = code.body();
    let span = body.span(e).clone();
    match body.expr(e) {
      Expr::Var(n) => self.var(&span, n, env),
      Expr::Lam { args, body } => Ok(Val::Closure(Rc::new(Closure::Lambda {
        code: code.clone(),
        params: args.len(),
        body: *body,
        env: env.clone(),
      }))),
      Expr::Nullary(body) => Ok(Val::Closure(Rc::new(Closure::Lambda {
        code: code.clone(),
        params: 0,
        body: *body,
        env: env.clone(),
      }))),
      Expr::Let { arg, value, body } => {
        let v = self.eval(code, *value, env)?;
        let v = match &arg.ty {
          Some(t) => self.check_type(&span, v, t)?,
          None => v,
        };
        let inner = env.extend([v]);
        self.eval(code, *body, &inner)
      },
      Expr::Sequence(a, b) => {
        self.eval(code, *a, env)?;
        self.eval(code, *b, env)
      },
      Expr::App { func, args } => {
        if let Expr::Builtin(b) = body.expr(*func) {
          let b = *b;
          let mut vals = Vec::with_capacity(args.len());
          for a in args {
            vals.push(self.eval(code, *a, env)?);
          }
          return self.native(&span, b, vals);
        }
        let f = self.eval(code, *func, env)?;
        let mut vals = Vec::with_capacity(args.len());
        for a in args {
          vals.push(self.eval(code, *a, env)?);
        }
        self.apply(&span, &f, vals)
      },
      Expr::Form(f) => self.form(code, &span, f, env),
      Expr::Builtin(b) => Ok(Val::Closure(Rc::new(Closure::Native {
        builtin: *b,
        args: Vec::new(),
      }))),
      Expr::HostNative(_) => stop(&span, "a REPL native in module code"),
      Expr::Const(l) => Ok(match l {
        Literal::String(s) => Val::Str(self.t.str(s)),
        Literal::Integer(i) => Val::Int(self.t.int(i.clone())),
        Literal::Decimal(d) => Val::Dec(self.t.int(dec_scaled(d))),
        Literal::Unit => Val::Unit,
        Literal::Bool(b) => Val::Bool(self.t.bool(*b)),
      }),
      Expr::List(items) => {
        let mut vals = Vec::with_capacity(items.len());
        for i in items {
          vals.push(self.eval(code, *i, env)?);
        }
        Ok(self.list(vals))
      },
      Expr::Object(fields) => {
        let mut out = BTreeMap::new();
        for (k, v) in fields {
          let v = self.eval(code, *v, env)?;
          out.entry(k.0.clone()).or_insert(v);
        }
        Ok(Val::Obj(out))
      },
      Expr::Value(v) => match Val::literal(&mut self.t, v) {
        Some(v) => Ok(v),
        None => stop(&span, "a stored value of this type in code"),
      },
    }
  }

  /// A list literal of values of one type.
  pub(crate) fn list(&mut self, vals: Vec<Val>) -> Val {
    let elem = vals.first().and_then(Val::ty);
    let homogeneous = elem
      .as_ref()
      .filter(|e| value::sort_of(e).is_some() && vals.iter().all(|v| v.ty().as_ref() == Some(*e)));
    match homogeneous {
      Some(elem) => {
        let sort = value::sort_of(elem).unwrap_or(crate::smt::Sort::Bool);
        let ts: Option<Vec<TermId>> = vals.iter().map(|v| value::pack(&mut self.t, v)).collect();
        match ts {
          Some(ts) => Val::List(elem.clone(), self.t.seq_of(sort, &ts)),
          None => Val::Tuple(vals),
        }
      },
      None => Val::Tuple(vals),
    }
  }

  fn var(&mut self, span: &Span, n: &Name, env: &Locals) -> R<Val> {
    match &n.kind {
      NameKind::Bound(i) => match env.get(*i) {
        Some(v) => Ok(v.clone()),
        None => stop(span, format!("unbound variable {}", n.text)),
      },
      NameKind::TopLevel(m, _) => self.top_level(span, m, &n.text),
      NameKind::ModRef(m, _) => Ok(Val::ModRef(m.clone())),
      NameKind::Dynamic { member, index } => match env.get(*index) {
        Some(Val::ModRef(m)) => Ok(Val::Closure(Rc::new(Closure::User {
          module: m.clone(),
          name: member.clone(),
          args: Vec::new(),
        }))),
        Some(Val::ModName(ifaces, t)) => Ok(Val::Closure(Rc::new(Closure::Dynamic {
          ifaces: ifaces.clone(),
          module: *t,
          member: member.clone(),
          args: Vec::new(),
        }))),
        _ => stop(span, "a call through a value that is not a module reference"),
      },
    }
  }

  pub(crate) fn top_level(&mut self, span: &Span, module: &ModuleName, name: &str) -> R<Val> {
    if let Some(ModuleData::Interface(iface)) = self.world.modules.get(module) {
      let value = iface.defs.iter().find_map(|d| match d {
        kda_pact_ir::IfDef::Const(c) if *c.spec.name == *name => match &c.value {
          kda_pact_ir::ConstValue::Value(v) => Some(v.clone()),
          kda_pact_ir::ConstValue::Term(_) => None,
        },
        _ => None,
      });
      return match value.and_then(|v| Val::literal(&mut self.t, &v)) {
        Some(v) => Ok(v),
        None => stop(
          span,
          format!("{module}.{name} is not a constant of a type the encoding supports"),
        ),
      };
    }
    let Some((m, i)) = self.world.def(module, name) else {
      return stop(span, format!("{module}.{name} is not loaded"));
    };
    match &m.defs[i] {
      Def::Defun(_) | Def::Cap(_) | Def::Pact(_) => Ok(Val::Closure(Rc::new(Closure::User {
        module: module.clone(),
        name: Text::from(name),
        args: Vec::new(),
      }))),
      Def::Const(c) => match &c.value {
        kda_pact_ir::ConstValue::Value(v) => match Val::literal(&mut self.t, v) {
          Some(v) => Ok(v),
          None => stop(span, format!("constant {name} of this type")),
        },
        kda_pact_ir::ConstValue::Term(_) => stop(span, format!("constant {name} has not been evaluated")),
      },
      Def::Table(t) => Ok(Val::Table(Rc::new(TableRef {
        key: Text::from(format!("{module}.{name}")),
        module: module.clone(),
        name: Text::from(name),
        columns: t
          .schema
          .fields
          .iter()
          .map(|(k, ty)| (k.0.clone(), crate::prop::elab::ty_of(ty)))
          .collect(),
      }))),
      Def::Schema(_) => stop(span, format!("schema {name} used as a value")),
    }
  }

  pub(crate) fn apply(&mut self, span: &Span, f: &Val, args: Vec<Val>) -> R<Val> {
    let Val::Closure(c) = f else {
      return stop(span, "applying a value that is not a function");
    };
    match &**c {
      Closure::Lambda {
        code,
        params,
        body,
        env,
      } => {
        if args.len() < *params {
          return Ok(Val::Closure(Rc::new(Closure::Lambda {
            code: code.clone(),
            params: params - args.len(),
            body: *body,
            env: env.extend(args),
          })));
        }
        if args.len() > *params {
          return stop(span, "a lambda applied to too many arguments");
        }
        let lambda_key = (code.module.name.clone(), code.def, *body);
        if self.st.active_lambdas.contains(&lambda_key) {
          return stop(
            span,
            "recursive lambda application cannot be verified by bounded symbolic unrolling",
          );
        }
        if self.st.depth >= MAX_SYM_CALL_DEPTH {
          return stop(
            span,
            format!("symbolic call depth limit ({MAX_SYM_CALL_DEPTH}) exceeded while unrolling lambda application"),
          );
        }
        let inner = env.extend(args);
        let code = code.clone();
        self.st.depth += 1;
        self.st.active_lambdas.push(lambda_key);
        let r = self.eval(&code, *body, &inner);
        self.st.active_lambdas.pop();
        self.st.depth -= 1;
        r
      },
      Closure::Dynamic {
        ifaces,
        module,
        member,
        args: pre,
      } => {
        let mut all = pre.clone();
        all.extend(args);
        self.call_dynamic(span, ifaces, *module, member, &all)
      },
      Closure::User {
        module,
        name,
        args: pre,
      } => {
        let mut all = pre.clone();
        all.extend(args);
        self.call(span, module, name, all)
      },
      Closure::Native { builtin, args: pre } => {
        let mut all = pre.clone();
        all.extend(args);
        let b = builtin.for_arity(all.len());
        if all.len() < b.arity() {
          return Ok(Val::Closure(Rc::new(Closure::Native { builtin: b, args: all })));
        }
        self.native(span, b, all)
      },
    }
  }

  /// Calls a module function, makes a capability token, or refuses a
  /// nested defpact.
  pub(crate) fn call(&mut self, span: &Span, module: &ModuleName, name: &str, args: Vec<Val>) -> R<Val> {
    let Some((owner, index)) = self.world.def(module, name) else {
      return stop(span, format!("{module}.{name} is not loaded"));
    };
    match &owner.defs[index] {
      Def::Defun(d) => {
        if args.len() < d.args.len() {
          return Ok(Val::Closure(Rc::new(Closure::User {
            module: module.clone(),
            name: Text::from(name),
            args,
          })));
        }
        if args.len() > d.args.len() {
          return stop(span, format!("{name} applied to too many arguments"));
        }
        if self.st.active_calls.iter().any(|(m, n)| m == module && &**n == name) {
          return stop(
            span,
            format!("recursive call to {module}.{name} cannot be verified by bounded symbolic unrolling"),
          );
        }
        if self.st.depth >= MAX_SYM_CALL_DEPTH {
          return stop(
            span,
            format!("symbolic call depth limit ({MAX_SYM_CALL_DEPTH}) exceeded calling {module}.{name}"),
          );
        }
        let mut checked = Vec::with_capacity(args.len());
        for (a, v) in d.args.iter().zip(args) {
          checked.push(match &a.ty {
            Some(t) => self.check_type(span, v, t)?,
            None => v,
          });
        }
        let named: Vec<(Text, Val)> = d
          .args
          .iter()
          .map(|a| a.name.clone())
          .zip(checked.iter().cloned())
          .collect();
        self.event(EventKind::Enter {
          what: "function",
          name: format!("{module}.{name}"),
          args: named,
        });
        let code = Code {
          module: owner.clone(),
          def: index,
          part: Part::Main,
        };
        let root = function_body(&d.body);
        self.st.depth += 1;
        self.st.modules.push(module.clone());
        self.st.active_calls.push((module.clone(), Text::from(name)));
        let purity = self.st.purity;
        if self.st.reentrant.contains(module) {
          self.st.purity = Purity::ReadOnly;
        }
        let r = self.eval(&code, root, &Locals::default().extend(checked));
        self.st.purity = purity;
        self.st.active_calls.pop();
        self.st.modules.pop();
        self.st.depth -= 1;
        let v = self.returned(span, r?, d.spec.ty.as_ref())?;
        self.event(EventKind::Return(v.clone()));
        Ok(v)
      },
      Def::Cap(c) => {
        if args.len() != c.args.len() {
          return stop(
            span,
            format!("capability {name} applied to the wrong number of arguments"),
          );
        }
        let mut checked = Vec::with_capacity(args.len());
        for (a, v) in c.args.iter().zip(args) {
          checked.push(match &a.ty {
            Some(t) => self.check_type(span, v, t)?,
            None => v,
          });
        }
        Ok(Val::Cap(CapVal {
          module: module.clone(),
          name: Text::from(name),
          args: checked,
        }))
      },
      Def::Pact(_) => stop(span, format!("a call to defpact {name} from code")),
      _ => stop(span, format!("{name} is not a function")),
    }
  }

  /// A call through a module reference not known statically: to each
  /// loaded module implementing its interfaces, under the condition that
  /// the reference names it, and otherwise to a module no model knows,
  /// which returns any value of the member's declared type and may fail.
  /// The calling module's functions run read-only meanwhile, as the VM's
  /// reentrancy rule has them; anything else (another module's tables, a
  /// managed capability's remaining amount) the unknown module may change.
  fn call_dynamic(
    &mut self,
    span: &Span,
    ifaces: &BTreeSet<ModuleName>,
    module: TermId,
    member: &Text,
    args: &[Val],
  ) -> R<Val> {
    if self.st.pact.is_some() {
      return stop(span, "a call through a module reference in a defpact");
    }
    let Some(declared) = ifaces.iter().find_map(|i| match self.world.modules.get(i) {
      Some(ModuleData::Interface(iface)) => iface.defs.iter().find_map(|d| match d {
        kda_pact_ir::IfDef::Defun(f) if f.spec.name == *member => Some(f.spec.ty.clone()),
        _ => None,
      }),
      _ => None,
    }) else {
      return stop(
        span,
        format!("a call to {member} through a module reference whose interface is not loaded"),
      );
    };
    let unit = matches!(
      declared,
      Some(kda_pact_value::Type::Prim(kda_pact_value::PrimType::Unit))
    );
    let ret = declared.as_ref().and_then(crate::prop::elab::ty_of);
    if ret.is_none() && !unit {
      return stop(
        span,
        format!("a call to {member} through a module reference with no declared result type"),
      );
    }
    let candidates: Vec<ModuleName> = self
      .world
      .modules
      .iter()
      .filter_map(|(n, d)| match d {
        ModuleData::Module(m)
          if ifaces.iter().all(|i| m.implements.contains(i)) && m.defs.iter().any(|d| d.name() == &**member) =>
        {
          Some(n.clone())
        },
        _ => None,
      })
      .collect();
    let caller = self.current_module();
    let saved = self.st.path;
    self.st.reentrant.push(caller.clone());
    let mut named = Vec::new();
    let mut outcomes = Vec::new();
    for c in &candidates {
      let name = self.t.str(&c.to_string());
      let is = self.t.eq(module, name);
      self.st.path = self.t.and(saved, is);
      let v = self.call(span, c, member, args.to_vec());
      self.st.path = saved;
      let v = match v {
        Ok(v) => v,
        Err(e) => {
          self.st.reentrant.pop();
          return Err(e);
        },
      };
      named.push(is);
      outcomes.push((is, v));
    }
    self.st.reentrant.pop();
    let known = self.t.or_all(&named);
    if !named.is_empty() {
      self.prefer.push(known);
    }
    let other = self.t.not(known);
    self.st.path = self.t.and(saved, other);
    let user = self.t.fresh(&format!("{member}__user"), crate::smt::Sort::Bool);
    let fatal = self.t.fresh(&format!("{member}__fatal"), crate::smt::Sort::Bool);
    self.fail_if(fatal, true);
    self.fail_if(user, false);
    let g = self.guard();
    self.havoc_tables(g, &caller);
    self.st.unknown_calls.push((g, caller));
    self.st.path = saved;
    let mut result = match &ret {
      Some(t) => match Val::fresh(&mut self.t, &format!("{member}__result"), t) {
        Some(v) => v,
        None => return stop(span, "a call through a module reference with a result of this type"),
      },
      None => Val::Unit,
    };
    for (is, v) in outcomes.into_iter().rev() {
      let v = match &ret {
        Some(t) => self.coerce(span, v, t)?,
        None => v,
      };
      result = self.merge(span, is, v, result)?;
    }
    self.event(EventKind::Return(result.clone()));
    Ok(result)
  }

  /// Prefers models in which each module reference in `v` names a loaded
  /// module implementing its interfaces, which replay can pass.
  pub(crate) fn prefer_loaded_modules(&mut self, v: &Val) {
    match v {
      Val::ModName(ifaces, t) => {
        let names: Vec<String> = self
          .world
          .modules
          .iter()
          .filter(|(_, d)| matches!(d, ModuleData::Module(m) if ifaces.iter().all(|i| m.implements.contains(i))))
          .map(|(n, _)| n.to_string())
          .collect();
        let eqs: Vec<TermId> = names
          .iter()
          .map(|n| {
            let lit = self.t.str(n);
            self.t.eq(*t, lit)
          })
          .collect();
        if !eqs.is_empty() {
          let any = self.t.or_all(&eqs);
          self.prefer.push(any);
        }
      },
      Val::Obj(fields) => {
        for f in fields.values() {
          self.prefer_loaded_modules(f);
        }
      },
      _ => {},
    }
  }

  /// When a module no model knows may have changed a table of `owner`.
  pub(crate) fn changed_by_unknown(&mut self, owner: &ModuleName) -> TermId {
    let conds: Vec<TermId> = self
      .st
      .unknown_calls
      .iter()
      .filter(|(_, caller)| caller != owner)
      .map(|(c, _)| *c)
      .collect();
    self.t.or_all(&conds)
  }

  /// The VM's runtime check of a value against an annotation: a mismatch
  /// fails the transaction. A `read-msg` value takes the annotated type.
  pub(crate) fn check_type(&mut self, span: &Span, v: Val, t: &kda_pact_value::Type) -> R<Val> {
    use kda_pact_value::Type;
    let v = match (&v, crate::prop::elab::ty_of(t)) {
      (Val::Tuple(items), Some(ty @ Ty::List(_))) if items.is_empty() => return Ok(self.empty_list(&ty)),
      (Val::Msg { .. }, Some(ty)) => return self.coerce(span, v, &ty),
      (Val::Msg { .. }, None) => return stop(span, "a message value of this type"),
      _ => v,
    };
    let matches = match (t, &v) {
      (Type::Any | Type::AnyList | Type::AnyObject, _) => match t {
        Type::AnyList => matches!(v, Val::List(..)),
        Type::AnyObject => matches!(v, Val::Obj(_)),
        _ => true,
      },
      (Type::Prim(kda_pact_value::PrimType::Unit), Val::Unit)
      | (Type::ModRef(_), Val::ModRef(_) | Val::ModName(..))
      | (Type::Table(_), Val::Table(_))
      | (Type::CapToken, Val::Cap(_)) => true,
      (Type::Object(s), Val::Obj(fields)) => {
        let schema: Option<BTreeMap<Text, Ty>> = s
          .fields
          .iter()
          .map(|(k, t)| Some((k.0.clone(), crate::prop::elab::ty_of(t)?)))
          .collect();
        match schema {
          Some(schema) => {
            // A partial object passes a schema check in some positions;
            // fields are compared where the value has them.
            fields.len() == schema.len()
              && fields
                .iter()
                .all(|(k, v)| schema.get(k).is_some_and(|t| v.ty().as_ref() == Some(t)))
          },
          None => true,
        }
      },
      _ => match crate::prop::elab::ty_of(t) {
        Some(ty) => v.ty().as_ref() == Some(&ty),
        None => true,
      },
    };
    if !matches {
      self.fail(true);
    }
    Ok(v)
  }

  /// A function's result: Chainweb runs with runtime return-type checks
  /// off (`DisableRuntimeRTC`), so the annotation only fixes the type of a
  /// value whose type the code left open.
  pub(crate) fn returned(&mut self, span: &Span, v: Val, ty: Option<&kda_pact_value::Type>) -> R<Val> {
    match ty.and_then(crate::prop::elab::ty_of) {
      Some(t) => self.coerce(span, v, &t),
      None => Ok(v),
    }
  }

  /// A `read-msg` value at the type the code uses it as, an empty list
  /// literal as a list of the type's elements; other values unchanged.
  pub(crate) fn coerce(&mut self, span: &Span, v: Val, ty: &Ty) -> R<Val> {
    match v {
      Val::Msg { key } => self.msg_value(span, key, ty),
      Val::Tuple(items) if items.is_empty() && matches!(ty, Ty::List(_)) => Ok(self.empty_list(ty)),
      other => Ok(other),
    }
  }

  /// An empty list of a list type.
  pub(crate) fn empty_list(&mut self, ty: &Ty) -> Val {
    match ty {
      Ty::List(e) => match value::sort_of(e) {
        Some(s) => Val::List((**e).clone(), self.t.empty_seq(s)),
        None => Val::Tuple(Vec::new()),
      },
      _ => Val::Tuple(Vec::new()),
    }
  }

  fn form(&mut self, code: &Code, span: &Span, form: &Form, env: &Locals) -> R<Val> {
    match form {
      Form::And(a, b) | Form::Or(a, b) => {
        let av = self.eval(code, *a, env)?;
        let at = self.bool_of(span, av)?;
        let is_and = matches!(form, Form::And(..));
        let saved = self.st.path;
        let cont = if is_and { at } else { self.t.not(at) };
        self.st.path = self.t.and(saved, cont);
        let bv = self.eval(code, *b, env);
        self.st.path = saved;
        let bt = self.bool_of(span, bv?)?;
        let r = if is_and { self.t.and(at, bt) } else { self.t.or(at, bt) };
        Ok(Val::Bool(r))
      },
      Form::If(c, a, b) => {
        let cv = self.eval(code, *c, env)?;
        let ct = self.bool_of(span, cv)?;
        let saved = self.st.path;
        self.st.path = self.t.and(saved, ct);
        let av = self.eval(code, *a, env);
        let nc = self.t.not(ct);
        self.st.path = self.t.and(saved, nc);
        let bv = match av {
          Ok(av) => self.eval(code, *b, env).map(|bv| (av, bv)),
          Err(e) => Err(e),
        };
        self.st.path = saved;
        let (av, bv) = bv?;
        self.merge(span, ct, av, bv)
      },
      Form::Enforce(c, _msg) => {
        let cv = self.eval(code, *c, env)?;
        let ct = self.bool_of(span, cv)?;
        let text = render_expr(code.body(), *c);
        self.event(EventKind::Assert { text, holds: ct });
        let nc = self.t.not(ct);
        self.fail_if(nc, false);
        Ok(Val::Bool(self.t.tru()))
      },
      Form::EnforceOne(_msg, list) => self.enforce_one(code, span, *list, env),
      Form::WithCapability(cap, body) => {
        let cv = self.eval(code, *cap, env)?;
        let Val::Cap(token) = cv else {
          return stop(span, "with-capability of a value that is not a capability token");
        };
        self.with_capability(span, token, |s| s.eval(code, *body, env))
      },
      Form::Try(default, body) => self.try_form(code, *default, *body, env),
      Form::CreateUserGuard(app) => self.create_user_guard(code, span, *app, env),
      Form::Error(msg) => {
        // The transaction fails either way; only inside `try` does it
        // matter whether the message itself fails first.
        if let Err(stop) = self.eval(code, *msg, env)
          && self.isolation > 0
        {
          return Err(stop);
        }
        self.fail(false);
        Ok(Val::Unit)
      },
      Form::Pure(e) => {
        let saved = self.st.purity;
        self.st.purity = Purity::ReadOnly;
        let r = self.eval(code, *e, env);
        self.st.purity = saved;
        r
      },
    }
  }

  /// Runs `f` as `try`'s and `enforce-one`'s bodies run: read-only, with
  /// failures counted apart. Returns the value, whether the body failed
  /// with a user error first, and whether it failed with any other error.
  fn isolated(&mut self, f: impl FnOnce(&mut Self) -> R<Val>) -> R<(Val, TermId, TermId)> {
    let fls = self.t.fls();
    let (ok0, user0, fatal0, purity0) = (self.st.ok, self.st.user, self.st.fatal, self.st.purity);
    self.st.user = fls;
    self.st.fatal = fls;
    self.st.purity = Purity::ReadOnly;
    let managed_len = self.st.managed.len();
    self.isolation += 1;
    let r = f(self);
    self.isolation -= 1;
    let (user, fatal) = (self.st.user, self.st.fatal);
    let body_ok = self.st.ok;
    for m in &mut self.st.managed[managed_len..] {
      m.guard = self.t.and(m.guard, body_ok);
    }
    self.st.purity = purity0;
    self.st.user = user0;
    let nf = self.t.not(fatal);
    self.st.ok = self.t.and(ok0, nf);
    let first_fatal = self.t.and(ok0, fatal);
    self.st.fatal = self.t.or(fatal0, first_fatal);
    Ok((r?, user, fatal))
  }

  fn try_form(&mut self, code: &Code, default: ExprId, body: ExprId, env: &Locals) -> R<Val> {
    let span = code.span(body).clone();
    let (bv, recovered, _) = self.isolated(|s| s.eval(code, body, env))?;
    let saved = self.st.path;
    self.st.path = self.t.and(saved, recovered);
    let dv = self.eval(code, default, env);
    self.st.path = saved;
    let dv = dv?;
    self.merge(&span, recovered, dv, bv)
  }

  fn enforce_one(&mut self, code: &Code, span: &Span, list: ExprId, env: &Locals) -> R<Val> {
    let Expr::List(items) = code.body().expr(list) else {
      return stop(span, "enforce-one of a list that is not literal");
    };
    let items = items.clone();
    if items.is_empty() {
      self.fail(false);
      return Ok(Val::Bool(self.t.tru()));
    }
    let saved = self.st.path;
    let mut active = self.t.tru();
    for c in items {
      self.st.path = self.t.and(saved, active);
      let (v, user, fatal) = self.isolated(|s| s.eval(code, c, env))?;
      let vt = self.bool_of(span, v)?;
      let failed = self.t.or(user, fatal);
      let nf = self.t.not(failed);
      let passed = self.t.and(nf, vt);
      let np = self.t.not(passed);
      let nfatal = self.t.not(fatal);
      active = self.t.and_all(&[active, np, nfatal]);
    }
    self.st.path = saved;
    self.fail_if(active, false);
    Ok(Val::Bool(self.t.tru()))
  }

  pub(crate) fn bool_of(&mut self, span: &Span, v: Val) -> R<TermId> {
    if let Val::Bool(t) = self.coerce(span, v, &Ty::Bool)? {
      return Ok(t);
    }
    self.fail(true);
    Ok(self.t.fls())
  }

  /// `ite` over values.
  pub(crate) fn merge(&mut self, span: &Span, cond: TermId, then: Val, otherwise: Val) -> R<Val> {
    if let Some(v) = self.t.as_bool(cond) {
      return Ok(if v { then } else { otherwise });
    }
    Ok(match (then, otherwise) {
      (Val::Unit, Val::Unit) => Val::Unit,
      (Val::Bool(x), Val::Bool(y)) => Val::Bool(self.t.ite(cond, x, y)),
      (Val::Int(x), Val::Int(y)) => Val::Int(self.t.ite(cond, x, y)),
      (Val::Dec(x), Val::Dec(y)) => Val::Dec(self.t.ite(cond, x, y)),
      (Val::Str(x), Val::Str(y)) => Val::Str(self.t.ite(cond, x, y)),
      (Val::Time(x), Val::Time(y)) => Val::Time(self.t.ite(cond, x, y)),
      (Val::List(e1, x), Val::List(e2, y)) if e1 == e2 => Val::List(e1, self.t.ite(cond, x, y)),
      (Val::Tuple(x), Val::List(e, y)) if x.is_empty() => {
        let empty = self.empty_list(&Ty::List(Box::new(e.clone())));
        let Some(empty) = empty.term() else {
          return stop(span, "an empty list of objects");
        };
        Val::List(e, self.t.ite(cond, empty, y))
      },
      (Val::List(e, x), Val::Tuple(y)) if y.is_empty() => {
        let empty = self.empty_list(&Ty::List(Box::new(e.clone())));
        let Some(empty) = empty.term() else {
          return stop(span, "an empty list of objects");
        };
        Val::List(e, self.t.ite(cond, x, empty))
      },
      (Val::Tuple(x), Val::Tuple(y)) if x.len() == y.len() => {
        let mut out = Vec::with_capacity(x.len());
        for (then, otherwise) in x.into_iter().zip(y) {
          out.push(self.merge(span, cond, then, otherwise)?);
        }
        Val::Tuple(out)
      },
      (Val::Guard(x), Val::Guard(y)) => {
        let term = self.t.ite(cond, x.term, y.term);
        let nc = self.t.not(cond);
        let mut prov = Vec::new();
        for mut p in x.prov {
          p.cond = self.t.and(p.cond, cond);
          prov.push(p);
        }
        for mut p in y.prov {
          p.cond = self.t.and(p.cond, nc);
          prov.push(p);
        }
        Val::Guard(GuardVal {
          term,
          kind: value::GuardKind::Opaque,
          prov,
        })
      },
      (Val::Rec(f1, x), Val::Rec(f2, y)) if f1 == f2 => Val::Rec(f1, self.t.ite(cond, x, y)),
      (then @ Val::Rec(..), otherwise @ Val::Obj(_)) | (then @ Val::Obj(_), otherwise @ Val::Rec(..)) => {
        let then = value::unpack(&mut self.t, then);
        let otherwise = value::unpack(&mut self.t, otherwise);
        return self.merge(span, cond, then, otherwise);
      },
      (Val::Obj(x), Val::Obj(y)) if x.keys().eq(y.keys()) => {
        let mut out = BTreeMap::new();
        for ((k, then), (_, otherwise)) in x.into_iter().zip(y) {
          out.insert(k, self.merge(span, cond, then, otherwise)?);
        }
        Val::Obj(out)
      },
      (Val::Msg { key: k1 }, Val::Msg { key: k2 }) if k1 == k2 => Val::Msg { key: k1 },
      (Val::ModName(i, x), Val::ModName(_, y)) => Val::ModName(i, self.t.ite(cond, x, y)),
      (Val::ModName(i, x), Val::ModRef(m)) => {
        let y = self.t.str(&m.to_string());
        Val::ModName(i, self.t.ite(cond, x, y))
      },
      (Val::ModRef(m), Val::ModName(i, y)) => {
        let x = self.t.str(&m.to_string());
        Val::ModName(i, self.t.ite(cond, x, y))
      },
      (then, otherwise) => {
        // A branch whose value cannot be used because it always fails
        // does not need to agree with the other.
        let not_c = self.t.not(cond);
        let a_dead = self.branch_dead(cond);
        let b_dead = self.branch_dead(not_c);
        match (a_dead, b_dead) {
          (true, _) => otherwise,
          (_, true) => then,
          _ => return stop(span, "branches of different types"),
        }
      },
    })
  }

  /// Whether nothing can succeed on the path extended by `c`, as far as
  /// the terms show without a solver.
  fn branch_dead(&mut self, c: TermId) -> bool {
    let reach = self.t.and_all(&[self.st.path, c, self.st.ok]);
    self.t.as_bool(reach) == Some(false)
  }
}

/// The expression a function's body evaluates: inside the lambda lowering
/// wraps it in.
pub(crate) fn function_body(body: &kda_pact_ir::Body) -> ExprId {
  match body.expr(body.root()) {
    Expr::Lam { body, .. } | Expr::Nullary(body) => *body,
    _ => body.root(),
  }
}

/// Code as Pact source writes it, for traces.
pub(crate) fn render_expr(body: &kda_pact_ir::Body, e: ExprId) -> String {
  let mut out = String::new();
  render_into(body, e, &mut out, 0);
  out
}

fn render_into(body: &kda_pact_ir::Body, expr: ExprId, out: &mut String, depth: usize) {
  use std::fmt::Write as _;
  if depth > 12 {
    out.push_str("...");
    return;
  }
  let list = |out: &mut String, head: &str, items: &[ExprId]| {
    out.push('(');
    out.push_str(head);
    for i in items {
      out.push(' ');
      render_into(body, *i, out, depth + 1);
    }
    out.push(')');
  };
  match body.expr(expr) {
    Expr::Var(n) => out.push_str(&n.text),
    Expr::Builtin(b) => out.push_str(b.name()),
    Expr::Const(l) => match l {
      Literal::String(s) => {
        let _ = write!(out, "{s:?}");
      },
      Literal::Integer(i) => {
        let _ = write!(out, "{i}");
      },
      Literal::Decimal(d) => out.push_str(&d.to_pact_string()),
      Literal::Unit => out.push_str("()"),
      Literal::Bool(b) => {
        let _ = write!(out, "{b}");
      },
    },
    Expr::App { func, args } => {
      let mut head = String::new();
      render_into(body, *func, &mut head, depth + 1);
      list(out, &head, args);
    },
    Expr::Form(f) => match f {
      Form::And(a, b) => list(out, "and", &[*a, *b]),
      Form::Or(a, b) => list(out, "or", &[*a, *b]),
      Form::If(c, a, b) => list(out, "if", &[*c, *a, *b]),
      Form::Enforce(c, m) => list(out, "enforce", &[*c, *m]),
      Form::EnforceOne(m, l) => list(out, "enforce-one", &[*m, *l]),
      Form::WithCapability(c, b) => list(out, "with-capability", &[*c, *b]),
      Form::Try(a, b) => list(out, "try", &[*a, *b]),
      Form::CreateUserGuard(a) => list(out, "create-user-guard", &[*a]),
      Form::Error(a) => list(out, "error", &[*a]),
      Form::Pure(a) => list(out, "pure", &[*a]),
    },
    Expr::List(items) => {
      out.push('[');
      for (i, x) in items.iter().enumerate() {
        if i > 0 {
          out.push(' ');
        }
        render_into(body, *x, out, depth + 1);
      }
      out.push(']');
    },
    Expr::Object(fields) => {
      out.push('{');
      for (i, (k, v)) in fields.iter().enumerate() {
        if i > 0 {
          out.push_str(", ");
        }
        let _ = write!(out, "{:?}: ", k.0);
        render_into(body, *v, out, depth + 1);
      }
      out.push('}');
    },
    Expr::Lam { body: b, .. } | Expr::Nullary(b) => {
      out.push_str("(lambda ");
      render_into(body, *b, out, depth + 1);
      out.push(')');
    },
    Expr::Let { arg, value, body: b } => {
      let _ = write!(out, "(let (({} ", arg.name);
      render_into(body, *value, out, depth + 1);
      out.push_str(")) ");
      render_into(body, *b, out, depth + 1);
      out.push(')');
    },
    Expr::Sequence(a, b) => {
      render_into(body, *a, out, depth + 1);
      out.push(' ');
      render_into(body, *b, out, depth + 1);
    },
    Expr::HostNative(_) | Expr::Value(_) => out.push_str("<value>"),
  }
}

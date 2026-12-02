//! The executable form of an IR body.
//!
//! Each body (a definition's, a defpact step's, a transaction's term) is
//! compiled once into nodes whose locals are frame slots instead of de
//! Bruijn indices, whose literals are values, and whose saturated native
//! applications are direct calls. Every node keeps its expression's span,
//! and nodes correspond to the expressions the IR evaluator visited, in
//! the same order, so gas, errors and coverage are unchanged.
//!
//! A function (the body itself, or a lambda in it) runs in one frame:
//! slots `0..arity` hold its parameters, the rest its captured variables
//! and `let` binders, each with a slot of its own. A lambda copies the
//! variables it captures when it is created. Pact values are immutable,
//! so the copy is indistinguishable from the shared environment it
//! replaces, and Pact forbids recursion, so frames are bounded by the
//! call chain.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use kda_pact_db::{DefRef, DefView};
use kda_pact_ir::{Arg, Body, Builtin, Def, Expr, ExprId, Form, HostNativeId, Literal, Module, NameKind, Span, Step};
use kda_pact_value::{Field, FullyQualifiedName, ModRef, PactValue, Text, Type};

use crate::state::Defs;
use crate::value::BodySel;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NodeId(u32);

/// One body's nodes, spans and functions.
#[derive(Debug)]
pub(crate) struct Code {
  nodes: Vec<Node>,
  /// The expression each node was compiled from, which its span is.
  exprs: Vec<ExprId>,
  spans: Arc<Vec<Span>>,
  /// Nodes evaluated with a check for native stack space: function
  /// entries, and every sixteenth level of nesting below one.
  checked: Vec<bool>,
  /// How many `TopLevel` nodes there are.
  top_level: u32,
  /// What each top-level name resolved to in the loaded definitions it
  /// was last looked up in. That map is kept alive here, so the address
  /// identifies its contents: a transaction that loads the same modules
  /// in the same order reuses the same map, and the resolutions with it.
  resolved: RefCell<Resolved>,
  /// The body itself, evaluated with its caller's binders as parameters.
  pub entry: Function,
  pub lambdas: Vec<Function>,
}

#[derive(Debug)]
pub(crate) struct Function {
  /// A lambda's parameters; the entry function has none of its own.
  pub params: Box<[Arg]>,
  pub body: NodeId,
  pub frame_size: u32,
  /// For each captured variable: its slot in the creating frame and its
  /// slot in this one.
  pub captures: Box<[(u32, u32)]>,
  /// The lambda expression, whose span is the function's.
  pub node: NodeId,
}

#[derive(Debug)]
pub(crate) enum Node {
  Local(u32),
  /// A de Bruijn index past every binder in scope.
  Unbound(Text),
  /// A module member, and its index among the body's top-level names.
  TopLevel(Box<FullyQualifiedName>, u32),
  Dynamic {
    slot: Option<u32>,
    member: Text,
    text: Text,
  },
  Value(PactValue),
  Lambda(u32),
  Let {
    slot: u32,
    ty: Option<Box<Type>>,
    value: NodeId,
    body: NodeId,
  },
  App {
    func: NodeId,
    args: Box<[NodeId]>,
  },
  /// A native applied to exactly its arity, called without building a
  /// closure; `func` is the native's own node.
  CallNative {
    native: Builtin,
    func: NodeId,
    args: Box<[NodeId]>,
  },
  /// Unary saturated native call with argument inline (no boxed slice).
  CallNative1 {
    native: Builtin,
    func: NodeId,
    arg: NodeId,
  },
  /// Binary saturated native call with arguments inline (no boxed slice).
  CallNative2 {
    native: Builtin,
    func: NodeId,
    a: NodeId,
    b: NodeId,
  },
  Sequence(NodeId, NodeId),
  Native(Builtin),
  HostNative(HostNativeId),
  List(Box<[NodeId]>),
  Object(Box<[(Field, NodeId)]>),
  /// Object literal whose compile-time keys are already strictly sorted and unique.
  ObjectSorted(Box<[(Field, NodeId)]>),
  Form(FormNode),
}

#[derive(Debug)]
pub(crate) enum FormNode {
  And(NodeId, NodeId),
  Or(NodeId, NodeId),
  If(NodeId, NodeId, NodeId),
  Enforce(NodeId, NodeId),
  Error(NodeId),
  Pure(NodeId),
  Try(NodeId, NodeId),
  /// The conditions when they are written as a list, which is all the
  /// form accepts.
  EnforceOne {
    msg: NodeId,
    conds: Option<Box<[NodeId]>>,
  },
  WithCapability(NodeId, NodeId),
  /// The function and arguments when the form applies a top-level name,
  /// which is all it accepts.
  CreateUserGuard(Option<(Box<FullyQualifiedName>, Box<[NodeId]>)>),
}

const CHECK_INTERVAL: u32 = 16;

impl Code {
  /// Compiles the expression `root` of `body`, evaluated with `binders`
  /// locals bound by the caller: a defun's parameters, a defcap's or
  /// defpact's arguments, none for a term.
  pub(crate) fn compile(body: &Body, root: ExprId, binders: u32) -> Self {
    let mut c = Compiler {
      ir: body,
      code: Self {
        nodes: Vec::with_capacity(body.len()),
        exprs: Vec::with_capacity(body.len()),
        spans: body.spans().clone(),
        checked: Vec::with_capacity(body.len()),
        top_level: 0,
        resolved: RefCell::default(),
        entry: Function {
          params: Box::default(),
          body: NodeId(0),
          frame_size: binders,
          captures: Box::default(),
          node: NodeId(0),
        },
        lambdas: Vec::new(),
      },
      scopes: vec![Scope::new(binders)],
    };
    let entry = c.expr(root, 0);
    let scope = c.scopes.pop().unwrap_or_else(|| Scope::new(binders));
    c.code.entry.body = entry;
    c.code.entry.node = entry;
    c.code.entry.frame_size = scope.size;
    c.code
  }

  #[must_use]
  pub(crate) fn node(&self, id: NodeId) -> &Node {
    &self.nodes[id.0 as usize]
  }

  #[must_use]
  pub(crate) fn span(&self, id: NodeId) -> &Span {
    &self.spans[self.exprs[id.0 as usize].0 as usize]
  }

  #[must_use]
  pub(crate) fn checked(&self, id: NodeId) -> bool {
    self.checked[id.0 as usize]
  }

  #[must_use]
  pub(crate) fn lambda(&self, i: u32) -> &Function {
    &self.lambdas[i as usize]
  }

  /// The definition top-level name `index`, `fqn`, names in `defs`.
  pub(crate) fn resolve(&self, defs: &Defs, index: u32, fqn: &FullyQualifiedName) -> Option<DefRef> {
    let mut r = self.resolved.borrow_mut();
    if !r.map.as_ref().is_some_and(|m| Arc::ptr_eq(m, defs.shared())) {
      r.map = Some(defs.shared().clone());
      r.defs.clear();
      r.defs.resize(self.top_level as usize, None);
    }
    let slot = &mut r.defs[index as usize];
    if let Some((d, _)) = slot {
      return Some(d.clone());
    }
    let d = defs.get(fqn)?.clone();
    *slot = Some((d.clone(), None));
    Some(d)
  }

  /// Clears cached top-level resolutions so this `Code` no longer holds
  /// strong references to loaded definition maps or `DefRef`s.
  pub(crate) fn clear_resolved(&self) {
    let mut r = self.resolved.borrow_mut();
    r.map = None;
    r.defs.clear();
  }

  /// Resolves top-level `index` as a `Defun` and caches a weak reference to
  /// its compiled [`Code`] directly in the call site slot, avoiding per-call
  /// [`CodeCache`] lookups without creating `Rc<Code>` reference cycles for
  /// recursive definitions.
  pub(crate) fn resolve_defun(
    &self,
    defs: &Defs,
    index: u32,
    fqn: &FullyQualifiedName,
    cache: &mut CodeCache,
  ) -> Option<(DefRef, Option<Rc<Code>>)> {
    let mut r = self.resolved.borrow_mut();
    if !r.map.as_ref().is_some_and(|m| Arc::ptr_eq(m, defs.shared())) {
      r.map = Some(defs.shared().clone());
      r.defs.clear();
      r.defs.resize(self.top_level as usize, None);
    }
    let slot = &mut r.defs[index as usize];
    if let Some((d, compiled)) = slot {
      if !matches!(d.view(), DefView::Defun(_)) {
        return None;
      }
      if let Some(code) = compiled.as_ref().and_then(Weak::upgrade) {
        return Some((d.clone(), Some(code)));
      }
      let code = cache.get(d, BodySel::Main);
      *compiled = code.as_ref().map(Rc::downgrade);
      return Some((d.clone(), code));
    }
    let d = defs.get(fqn)?.clone();
    let is_defun = matches!(d.view(), DefView::Defun(_));
    let compiled = if is_defun { cache.get(&d, BodySel::Main) } else { None };
    *slot = Some((d.clone(), compiled.as_ref().map(Rc::downgrade)));
    is_defun.then_some((d, compiled))
  }
}

#[derive(Debug, Default)]
struct Resolved {
  map: Option<Arc<BTreeMap<FullyQualifiedName, DefRef>>>,
  defs: Vec<Option<(DefRef, Option<Weak<Code>>)>>,
}

/// The binders of one function being compiled.
struct Scope {
  /// The slot of each binder in scope, innermost last.
  binders: Vec<u32>,
  captures: Vec<(u32, u32)>,
  size: u32,
}

impl Scope {
  fn new(params: u32) -> Self {
    Self {
      binders: (0..params).collect(),
      captures: Vec::new(),
      size: params,
    }
  }

  fn alloc(&mut self) -> u32 {
    self.size += 1;
    self.size - 1
  }
}

struct Compiler<'a> {
  ir: &'a Body,
  code: Code,
  /// Outermost first.
  scopes: Vec<Scope>,
}

impl Compiler<'_> {
  fn push(&mut self, node: Node, expr: ExprId, depth: u32) -> NodeId {
    let id = NodeId(u32::try_from(self.code.nodes.len()).unwrap_or(u32::MAX));
    self.code.nodes.push(node);
    self.code.exprs.push(expr);
    self.code.checked.push(depth.is_multiple_of(CHECK_INTERVAL));
    id
  }

  /// The slot de Bruijn index `index` names in the scope at `level`,
  /// capturing it from the enclosing functions as needed.
  fn resolve(&mut self, level: usize, index: u32) -> Option<u32> {
    let scope = &self.scopes[level];
    let bound = u32::try_from(scope.binders.len()).unwrap_or(u32::MAX);
    if index < bound {
      return Some(scope.binders[(bound - 1 - index) as usize]);
    }
    if level == 0 {
      return None;
    }
    let outer = self.resolve(level - 1, index - bound)?;
    let scope = &mut self.scopes[level];
    if let Some(&(_, inner)) = scope.captures.iter().find(|(o, _)| *o == outer) {
      return Some(inner);
    }
    let inner = scope.alloc();
    scope.captures.push((outer, inner));
    Some(inner)
  }

  fn local(&mut self, index: u32) -> Option<u32> {
    self.resolve(self.scopes.len() - 1, index)
  }

  fn exprs(&mut self, ids: &[ExprId], depth: u32) -> Box<[NodeId]> {
    ids.iter().map(|e| self.expr(*e, depth)).collect()
  }

  fn expr(&mut self, id: ExprId, depth: u32) -> NodeId {
    kda_pact_syntax::stack::grow(|| self.expr_inner(id, depth))
  }

  fn expr_inner(&mut self, id: ExprId, depth: u32) -> NodeId {
    let ir = self.ir;
    let d = depth + 1;
    let node = match ir.expr(id) {
      Expr::Var(name) => match &name.kind {
        NameKind::Bound(i) => match self.local(*i) {
          Some(slot) => Node::Local(slot),
          None => Node::Unbound(name.text.clone()),
        },
        NameKind::TopLevel(module, hash) => {
          let index = self.code.top_level;
          self.code.top_level += 1;
          Node::TopLevel(
            Box::new(FullyQualifiedName {
              module: module.clone(),
              name: name.text.clone(),
              hash: hash.clone(),
            }),
            index,
          )
        },
        NameKind::ModRef(module, ifs) => Node::Value(PactValue::ModRef(Arc::new(ModRef {
          module: module.clone(),
          implements: ifs.iter().cloned().collect(),
        }))),
        NameKind::Dynamic { member, index } => Node::Dynamic {
          slot: self.local(*index),
          member: member.clone(),
          text: name.text.clone(),
        },
      },
      Expr::Const(l) => Node::Value(literal(l)),
      Expr::Value(v) => Node::Value(v.clone()),
      Expr::Lam { args, body } => return self.lambda(id, args, *body, depth),
      Expr::Nullary(body) => return self.lambda(id, &[], *body, depth),
      Expr::Let { arg, value, body } => {
        let value = self.expr(*value, d);
        let slot = self.scope().alloc();
        self.scope().binders.push(slot);
        let body = self.expr(*body, d);
        self.scope().binders.pop();
        Node::Let {
          slot,
          ty: arg.ty.clone().map(Box::new),
          value,
          body,
        }
      },
      Expr::App { func, args } => {
        let f = self.expr(*func, d);
        match ir.expr(*func) {
          Expr::Builtin(b) if args.len() == b.arity() => match args.as_slice() {
            [a] => Node::CallNative1 {
              native: *b,
              func: f,
              arg: self.expr(*a, d),
            },
            [a, rhs] => Node::CallNative2 {
              native: *b,
              func: f,
              a: self.expr(*a, d),
              b: self.expr(*rhs, d),
            },
            _ => Node::CallNative {
              native: *b,
              func: f,
              args: self.exprs(args, d),
            },
          },
          _ => Node::App {
            func: f,
            args: self.exprs(args, d),
          },
        }
      },
      Expr::Sequence(a, b) => Node::Sequence(self.expr(*a, d), self.expr(*b, d)),
      Expr::Form(f) => Node::Form(self.form(f, d)),
      Expr::Builtin(b) => Node::Native(*b),
      Expr::HostNative(h) => Node::HostNative(*h),
      Expr::List(items) => Node::List(self.exprs(items, d)),
      Expr::Object(fields) => {
        let compiled: Box<[(Field, NodeId)]> = fields.iter().map(|(f, e)| (f.clone(), self.expr(*e, d))).collect();
        if compiled.windows(2).all(|w| w[0].0 < w[1].0) {
          Node::ObjectSorted(compiled)
        } else {
          Node::Object(compiled)
        }
      },
    };
    self.push(node, id, depth)
  }

  fn scope(&mut self) -> &mut Scope {
    let last = self.scopes.len() - 1;
    &mut self.scopes[last]
  }

  fn lambda(&mut self, expr: ExprId, params: &[Arg], body: ExprId, depth: u32) -> NodeId {
    let arity = u32::try_from(params.len()).unwrap_or(u32::MAX);
    self.scopes.push(Scope::new(arity));
    let body = self.expr(body, 0);
    let scope = self.scopes.pop().unwrap_or_else(|| Scope::new(arity));
    let index = u32::try_from(self.code.lambdas.len()).unwrap_or(u32::MAX);
    let id = self.push(Node::Lambda(index), expr, depth);
    self.code.lambdas.push(Function {
      params: params.into(),
      body,
      frame_size: scope.size,
      captures: scope.captures.into(),
      node: id,
    });
    id
  }

  fn form(&mut self, f: &Form, d: u32) -> FormNode {
    match f {
      Form::And(a, b) => FormNode::And(self.expr(*a, d), self.expr(*b, d)),
      Form::Or(a, b) => FormNode::Or(self.expr(*a, d), self.expr(*b, d)),
      Form::If(cond, then, other) => FormNode::If(self.expr(*cond, d), self.expr(*then, d), self.expr(*other, d)),
      Form::Enforce(c, m) => FormNode::Enforce(self.expr(*c, d), self.expr(*m, d)),
      Form::Error(m) => FormNode::Error(self.expr(*m, d)),
      Form::Pure(e) => FormNode::Pure(self.expr(*e, d)),
      Form::Try(default, body) => FormNode::Try(self.expr(*default, d), self.expr(*body, d)),
      Form::WithCapability(cap, body) => FormNode::WithCapability(self.expr(*cap, d), self.expr(*body, d)),
      Form::EnforceOne(msg, conds) => {
        let msg = self.expr(*msg, d);
        let conds = match self.ir.expr(*conds) {
          Expr::List(items) => Some(self.exprs(items, d)),
          _ => None,
        };
        FormNode::EnforceOne { msg, conds }
      },
      Form::CreateUserGuard(app) => {
        let target = match self.ir.expr(*app) {
          Expr::App { func, args } => match self.ir.expr(*func) {
            Expr::Var(kda_pact_ir::Name {
              text,
              kind: NameKind::TopLevel(m, h),
            }) => Some((
              Box::new(FullyQualifiedName {
                module: m.clone(),
                name: text.clone(),
                hash: h.clone(),
              }),
              args,
            )),
            _ => None,
          },
          _ => None,
        };
        FormNode::CreateUserGuard(target.map(|(fqn, args)| (fqn, self.exprs(args, d))))
      },
    }
  }
}

fn literal(l: &Literal) -> PactValue {
  match l {
    Literal::String(s) => PactValue::String(s.clone()),
    Literal::Integer(i) => PactValue::Integer(i.clone()),
    Literal::Decimal(d) => PactValue::Decimal(d.clone()),
    Literal::Unit => PactValue::Unit,
    Literal::Bool(b) => PactValue::Bool(*b),
  }
}

/// Definitions' compiled bodies, kept across transactions.
///
/// Entries are keyed by the decoded module or definition they were
/// compiled from, which each entry keeps alive so that its address cannot
/// be reused: an upgraded or re-read module is a new decode and compiles
/// anew. The module hash alone would not do, as two stored rows of one
/// hash can carry different locations.
#[derive(Debug, Default)]
pub(crate) struct CodeCache {
  sources: BTreeMap<usize, Source>,
  prune_at: usize,
}

#[derive(Debug)]
struct Source {
  keep: Keep,
  bodies: BTreeMap<(usize, BodySel), Rc<Code>>,
}

#[derive(Debug)]
enum Keep {
  Module(Arc<Module>),
  Def(Arc<Def>),
}

impl Keep {
  fn shared(&self) -> bool {
    match self {
      Self::Module(m) => Arc::strong_count(m) > 1,
      Self::Def(d) => Arc::strong_count(d) > 1,
    }
  }
}

impl CodeCache {
  /// The compiled body `sel` of `def`, or `None` where it has no such
  /// body: an interface member, a defconst, a malformed defun, a missing
  /// step.
  pub(crate) fn get(&mut self, def: &DefRef, sel: BodySel) -> Option<Rc<Code>> {
    let (addr, index) = match def {
      DefRef::Module(m, i) => (Arc::as_ptr(m).addr(), *i),
      DefRef::Owned(d) => (Arc::as_ptr(d).addr(), 0),
      DefRef::Interface(..) => return None,
    };
    if let Some(code) = self.sources.get(&addr).and_then(|s| s.bodies.get(&(index, sel))) {
      return Some(code.clone());
    }
    let code = Rc::new(compile_def(def.view(), sel)?);
    let keep = match def {
      DefRef::Module(m, _) => Keep::Module(m.clone()),
      DefRef::Owned(d) => Keep::Def(d.clone()),
      DefRef::Interface(..) => return None,
    };
    self
      .sources
      .entry(addr)
      .or_insert_with(|| Source {
        keep,
        bodies: BTreeMap::new(),
      })
      .bodies
      .insert((index, sel), code.clone());
    Some(code)
  }

  /// Drops what was compiled from modules nothing else holds any more,
  /// once the cache has doubled since it was last pruned.
  pub(crate) fn prune(&mut self) {
    if self.sources.len() <= self.prune_at {
      return;
    }
    self.prune_now();
    self.prune_at = (self.sources.len() * 2).max(64);
  }

  /// Clears all cached `Code.resolved` tables (breaking any `DefRef` ->
  /// `Arc<Module>` retention inside cached bodies) and drops entries whose
  /// source module or definition is no longer referenced externally.
  pub(crate) fn prune_now(&mut self) {
    for source in self.sources.values() {
      for code in source.bodies.values() {
        code.clear_resolved();
      }
    }
    self.sources.retain(|_, s| s.keep.shared());
  }

  #[cfg(test)]
  pub(crate) fn weak_codes(&self) -> Vec<Weak<Code>> {
    self
      .sources
      .values()
      .flat_map(|s| s.bodies.values().map(Rc::downgrade))
      .collect()
  }
}

fn compile_def(view: DefView<'_>, sel: BodySel) -> Option<Code> {
  let arity = |args: &[Arg]| u32::try_from(args.len()).unwrap_or(u32::MAX);
  match (view, sel) {
    (DefView::Defun(d), BodySel::Main) => {
      let root = d.body.root();
      match d.body.expr(root) {
        Expr::Lam { args, body } => Some(Code::compile(&d.body, *body, arity(args))),
        Expr::Nullary(body) => Some(Code::compile(&d.body, *body, 0)),
        _ => None,
      }
    },
    (DefView::Cap(c), BodySel::Main) => Some(Code::compile(&c.body, c.body.root(), arity(&c.args))),
    (DefView::Pact(p), BodySel::Step(i) | BodySel::Rollback(i)) => {
      let rollback = matches!(sel, BodySel::Rollback(_));
      let body = match p.steps.get(i)? {
        Step::Plain(b) => b,
        Step::WithRollback(b, r) => {
          if rollback {
            r
          } else {
            b
          }
        },
        Step::LegacyEntity { body, .. } => body,
        Step::LegacyEntityWithRollback { body, rollback: r, .. } => {
          if rollback {
            r
          } else {
            body
          }
        },
      };
      Some(Code::compile(body, body.root(), arity(&p.args)))
    },
    _ => None,
  }
}

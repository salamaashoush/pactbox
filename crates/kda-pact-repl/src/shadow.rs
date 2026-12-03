//! The REPL's native-shadowing check: a definition, parameter or binding
//! named like a native is an error in a script, which the chain never
//! checks because lowering resolves natives before locals.
//!
//! Each top-level form is checked before any of them runs. The order of
//! the shadows found is the reference's: a definition's name, then its
//! parameters, then its body, where an expression reports the names its
//! sub-expressions bind before its own.

use kda_pact_ir::{Builtin, SourceText, Span};
use kda_pact_syntax::ast::{
  Defcap, Defconst, Defpact, Defschema, Deftable, Defun, Expr, Interface, Item, Module, ModuleItem, PactStep, Param,
  SyntaxNode, SyntaxToken,
};

use crate::natives::ReplNative;

/// The module name the reference gives a script's own definitions.
const REPL_MODULE: &str = "#repl";

/// One binding named like a native.
#[derive(Clone, Debug)]
pub struct Shadow {
  pub name: String,
  pub span: Span,
  context: String,
}

impl Shadow {
  /// The notice the REPL prints for each shadow.
  #[must_use]
  pub fn notice(&self) -> String {
    format!(
      "Variable {} shadows native of the same name {}",
      self.name, self.context
    )
  }
}

/// Whether `name` names a native a source sees: the core natives, and the
/// REPL's in a script. Overloads have no name of their own. The natives
/// the reference lacks shadow nothing, so a script that names its own
/// definition like one runs as it does on the reference.
fn is_native(name: &str, script: bool) -> bool {
  Builtin::from_name(name).is_some() || (script && ReplNative::by_name(name).is_some_and(|n| !n.extension()))
}

#[derive(Clone, Copy)]
enum DefKind {
  Defun,
  Defcap,
  Defconst,
  Defpact,
  Defschema,
  Deftable,
}

impl DefKind {
  fn text(self) -> &'static str {
    match self {
      Self::Defun => "defun",
      Self::Defcap => "defcap",
      Self::Defconst => "defconst",
      Self::Defpact => "defpact",
      // The reference's `Pretty DefKind` misspells it.
      Self::Defschema => "defscema",
      Self::Deftable => "deftable",
    }
  }
}

struct Checker<'a> {
  src: SourceText<'a>,
  script: bool,
  found: Vec<Shadow>,
}

impl Checker<'_> {
  fn check(&mut self, name: &str, span: Span, context: &dyn Fn() -> String) {
    if is_native(name, self.script) {
      self.found.push(Shadow {
        name: name.to_owned(),
        span,
        context: context(),
      });
    }
  }

  fn token(&mut self, token: Option<SyntaxToken<'_>>, context: &dyn Fn() -> String) {
    if let Some(t) = token {
      let span = self.token_span(t);
      self.check(t.text(), span, context);
    }
  }

  fn token_span(&self, t: SyntaxToken<'_>) -> Span {
    let start = t.offset();
    let len = u32::try_from(t.text().len()).unwrap_or(u32::MAX);
    self.src.span(start, start.saturating_add(len))
  }

  fn node_span(&self, n: SyntaxNode<'_>) -> Span {
    let r = n.byte_range();
    self.src.span(r.start, r.end)
  }

  fn params<'p>(&mut self, params: impl Iterator<Item = Param<'p>>, context: &dyn Fn(usize) -> String) {
    for (i, p) in params.enumerate() {
      self.token(p.name(), &|| context(i));
    }
  }

  /// Post-order: every sub-expression's bindings, then this one's.
  fn expr(&mut self, node: SyntaxNode<'_>, context: &dyn Fn() -> String) {
    for child in node.child_nodes() {
      self.expr(child, context);
    }
    match Expr::cast(node) {
      Some(Expr::Let(l)) => {
        for b in l.binders() {
          self.token(b.param().and_then(Param::name), context);
        }
      },
      Some(Expr::Lambda(l)) => {
        for p in l.params() {
          self.token(p.name(), context);
        }
      },
      _ => {},
    }
  }

  fn body<'e>(&mut self, exprs: impl Iterator<Item = Expr<'e>>, context: &dyn Fn() -> String) {
    for e in exprs {
      self.expr(e.syntax(), context);
    }
  }

  fn function<'p>(
    &mut self,
    kind: DefKind,
    module: &str,
    name: Option<SyntaxToken<'p>>,
    params: impl Iterator<Item = Param<'p>>,
  ) -> String {
    let qn = format!("{module}.{}", name.map_or("", |t| t.text()));
    let k = kind.text();
    self.token(name, &|| format!("in the definition name of {k} {qn}"));
    self.params(params, &|i| format!("in definition {k} {qn} at argument position {i}"));
    qn
  }

  fn body_context(kind: DefKind, qn: &str) -> impl Fn() -> String + '_ {
    move || format!("in the body of definition {} {qn}", kind.text())
  }

  fn defun(&mut self, d: Defun<'_>, module: &str) {
    let qn = self.function(DefKind::Defun, module, d.name(), d.params());
    self.body(d.body(), &Self::body_context(DefKind::Defun, &qn));
  }

  fn defcap(&mut self, d: Defcap<'_>, module: &str) {
    let qn = self.function(DefKind::Defcap, module, d.name(), d.params());
    self.body(d.body(), &Self::body_context(DefKind::Defcap, &qn));
  }

  fn defpact(&mut self, d: Defpact<'_>, module: &str) {
    let qn = self.function(DefKind::Defpact, module, d.name(), d.params());
    let context = Self::body_context(DefKind::Defpact, &qn);
    for step in d.steps() {
      match step {
        PactStep::Step(s) => self.body(s.exprs(), &context),
        PactStep::WithRollback(s) => self.body(s.exprs(), &context),
      }
    }
  }

  fn defconst(&mut self, d: Defconst<'_>, module: &str) {
    let qn = self.function(DefKind::Defconst, module, d.name(), std::iter::empty());
    self.body(d.value().into_iter(), &Self::body_context(DefKind::Defconst, &qn));
  }

  /// A schema or table is reported over its whole definition.
  fn whole(&mut self, kind: DefKind, module: &str, node: SyntaxNode<'_>, name: Option<SyntaxToken<'_>>) {
    if let Some(t) = name {
      let span = self.node_span(node);
      let qn = format!("{module}.{}", t.text());
      self.check(t.text(), span, &|| {
        format!("in the definition name of {} {qn}", kind.text())
      });
    }
  }

  fn defschema(&mut self, d: Defschema<'_>, module: &str) {
    self.whole(DefKind::Defschema, module, d.0, d.name());
  }

  fn deftable(&mut self, d: Deftable<'_>, module: &str) {
    self.whole(DefKind::Deftable, module, d.0, d.name());
  }

  fn module(&mut self, m: Module<'_>) {
    let name = m.name().map_or("", |t| t.text());
    if !name.is_empty() {
      let span = self.node_span(m.0);
      self.check(name, span, &|| format!("in module name {name}"));
    }
    for item in m.items() {
      match item {
        ModuleItem::Defun(d) => self.defun(d, name),
        ModuleItem::Defcap(d) => self.defcap(d, name),
        ModuleItem::Defconst(d) => self.defconst(d, name),
        ModuleItem::Defpact(d) => self.defpact(d, name),
        ModuleItem::Defschema(d) => self.defschema(d, name),
        ModuleItem::Deftable(d) => self.deftable(d, name),
        ModuleItem::Defcircuit(_)
        | ModuleItem::Defledger(_)
        | ModuleItem::Definit(_)
        | ModuleItem::Defenum(_)
        | ModuleItem::Use(_)
        | ModuleItem::Implements(_)
        | ModuleItem::Bless(_) => {},
      }
    }
  }

  fn interface(&mut self, i: Interface<'_>) {
    let name = i.name().map_or("", |t| t.text());
    if !name.is_empty() {
      let span = self.node_span(i.0);
      self.check(name, span, &|| format!("in interface name {name}"));
    }
    for item in i.items() {
      match item {
        ModuleItem::Defun(d) => {
          self.function(DefKind::Defun, name, d.name(), d.params());
        },
        ModuleItem::Defcap(d) => {
          self.function(DefKind::Defcap, name, d.name(), d.params());
        },
        ModuleItem::Defpact(d) => {
          self.function(DefKind::Defpact, name, d.name(), d.params());
        },
        ModuleItem::Defconst(d) => self.defconst(d, name),
        // The reference names an interface's schema as the REPL's own.
        ModuleItem::Defschema(d) => self.defschema(d, REPL_MODULE),
        ModuleItem::Deftable(d) => self.deftable(d, name),
        ModuleItem::Defcircuit(_)
        | ModuleItem::Defledger(_)
        | ModuleItem::Definit(_)
        | ModuleItem::Defenum(_)
        | ModuleItem::Use(_)
        | ModuleItem::Implements(_)
        | ModuleItem::Bless(_) => {},
      }
    }
  }
}

/// Every native shadowed in one top-level form of `src`, a script unless
/// `src` is a `.pact` program.
#[must_use]
pub fn shadows(item: Item<'_>, src: SourceText<'_>, script: bool) -> Vec<Shadow> {
  let mut c = Checker {
    src,
    script,
    found: Vec::new(),
  };
  match item {
    Item::Module(m) => c.module(m),
    Item::Interface(i) => c.interface(i),
    Item::Defun(d) => c.defun(d, REPL_MODULE),
    Item::Defconst(d) => c.defconst(d, REPL_MODULE),
    Item::Expr(e) => c.expr(e.syntax(), &|| "in top level expression".to_owned()),
    Item::Use(_) => {},
  }
  c.found
}

#[cfg(test)]
mod tests {
  use super::is_native;

  #[test]
  fn natives_are_core_and_in_scripts_the_repls() {
    assert!(is_native("length", false));
    assert!(!is_native("expect", false));
    assert!(is_native("expect", true));
    assert!(!is_native("expect-failure-match", true));
    assert!(!is_native("enumerate-step", false));
  }
}

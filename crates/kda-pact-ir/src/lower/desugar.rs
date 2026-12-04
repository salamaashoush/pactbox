//! Syntax to surface terms: special forms, overloads and sugar removed,
//! names still as written. Every syntax-level error the reference reports
//! comes from here, so the whole of a module passes through this phase
//! before any name is resolved.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use kda_pact_crypto::PactHash;
use kda_pact_num::{Decimal, Integer};
use kda_pact_syntax::ast::{
  self, CapMeta as AstCapMeta, Expr as AstExpr, ModuleItem, NameParts, ObjectEntry, PactStep, SyntaxNode, SyntaxToken,
  Type as AstType,
};
use kda_pact_value::{Field, Hash, ModuleHash, ModuleName, NamespaceName, PrimType, QualifiedName, Text};

use crate::bind::{Binding, LiteralBinding, Rebound};
use crate::builtin::Builtin;
use crate::def::Import;
use crate::env::{Flags, HostApply};
use crate::error::{LowerError, LowerErrorKind as K};
use crate::extended::ModuleExtended;
use crate::model::Models;
use crate::term::{HostNativeId, Literal, Span};

use super::{LowerOptions, SourceText};

pub(super) type Result<T> = std::result::Result<T, LowerError>;

/// The bytes of a two-part name's first part, which resolution may read
/// as a namespace.
#[derive(Clone, Copy, Debug)]
pub(super) struct Head {
  pub start: u32,
  pub end: u32,
}

impl Head {
  fn of(t: SyntaxToken<'_>) -> Self {
    let start = t.offset();
    Self {
      start,
      end: start + u32::try_from(t.text().len()).unwrap_or(0),
    }
  }
}

#[derive(Clone, Debug)]
pub(super) enum PName {
  Bare(Text),
  /// With the head of a two-part name.
  Qualified(QualifiedName, Option<Head>),
  Dynamic {
    name: Text,
    member: Text,
  },
}

impl PName {
  /// `rawParsedName`: the last name a reader sees.
  pub(super) fn raw(&self) -> &Text {
    match self {
      Self::Bare(n) | Self::Dynamic { name: n, .. } => n,
      Self::Qualified(q, _) => &q.name,
    }
  }
}

#[derive(Clone, Debug)]
pub(super) enum TyName {
  Bare(Text),
  Qualified(QualifiedName, Option<Head>),
}

#[derive(Clone, Debug)]
pub(super) enum SType {
  Prim(PrimType),
  List(Box<SType>),
  AnyList,
  AnyObject,
  Any,
  ModRef(Vec<ModuleName>),
  Object(TyName),
  Table(TyName),
}

#[derive(Clone, Debug)]
pub(super) struct SArg {
  pub name: Text,
  pub ty: Option<SType>,
  pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FormKind {
  And,
  Or,
  If,
  EnforceOne,
  Enforce,
  WithCapability,
  Try,
  CreateUserGuard,
  Error,
  Pure,
}

/// The reference builds a number literal lazily and its terms are strict
/// in every field except lists, so forcing a term evaluates every literal
/// reachable from it without passing through a list (an application's
/// arguments, a list or object literal's elements, a defpact's steps).
/// `aborts` is the character the first such literal aborts on.
#[derive(Clone, Debug)]
pub(super) struct Node {
  pub term: Term,
  pub span: Span,
  pub aborts: Option<char>,
}

impl Node {
  /// Where the reference forces the term: an abort if it holds an invalid
  /// literal.
  pub(super) fn force(&self) -> Result<()> {
    self.aborts.map_or(Ok(()), |c| Err(abort(c)))
  }
}

/// `Char.digitToInt`'s abort, which the reference reports without a
/// position.
pub(super) fn abort(c: char) -> LowerError {
  LowerError::new(K::InvalidDigit(c), Span::default())
}

#[derive(Clone, Debug)]
pub(super) enum Term {
  Var(PName),
  Lam(Vec<SArg>, Box<Node>),
  Let(SArg, Box<Node>, Box<Node>),
  App(Box<Node>, Vec<Node>),
  Seq(Box<Node>, Box<Node>),
  Nullary(Box<Node>),
  Form(FormKind, Vec<Node>),
  Builtin(Builtin),
  Host(HostNativeId),
  Const(Literal),
  /// A number literal whose evaluation aborts on this character.
  InvalidNumber(char),
  List(Vec<Node>),
  Object(Vec<(Field, Node)>),
}

#[derive(Clone, Debug)]
pub(super) enum SMeta {
  Unmanaged,
  Event,
  Auto,
  Managed { index: u32, param: Text, manager: PName },
}

#[derive(Clone, Debug)]
pub(super) enum SStep {
  Step(Node),
  WithRollback(Node, Node),
}

#[derive(Clone, Debug)]
pub(super) struct Signature {
  pub spec_span: Span,
  pub ret: Option<SType>,
  pub args: Vec<SArg>,
}

#[derive(Clone, Debug)]
pub(super) enum SDefKind {
  Defun(Signature, Node),
  Const {
    spec_span: Span,
    ty: Option<SType>,
    value: Node,
  },
  Cap(Signature, Node, SMeta),
  Schema(BTreeMap<Field, SType>),
  Table(PName),
  Pact(Signature, Vec<SStep>),
  IfDefun(Signature),
  IfCap(Signature, SMeta),
  IfPact(Signature),
}

#[derive(Clone, Debug)]
pub(super) struct SDef {
  pub name: Text,
  pub span: Span,
  pub kind: SDefKind,
}

impl SDef {
  /// Forcing the definition forces its body or value; a defpact's steps
  /// are a list.
  pub(super) fn force(&self) -> Result<()> {
    match &self.kind {
      SDefKind::Defun(_, body) | SDefKind::Cap(_, body, _) | SDefKind::Const { value: body, .. } => body.force(),
      _ => Ok(()),
    }
  }
}

pub(super) enum SGov {
  KeySet(Text),
  Cap(Text),
}

pub(super) struct SImport {
  pub import: Import,
  pub span: Span,
}

pub(super) struct SModule {
  pub name: Text,
  pub governance: SGov,
  pub defs: Vec<SDef>,
  pub blessed: BTreeSet<ModuleHash>,
  pub imports: Vec<SImport>,
  pub implements: Vec<ModuleName>,
  pub models: Models,
  pub extended: ModuleExtended,
  pub span: Span,
}

pub(super) struct SInterface {
  pub name: Text,
  pub defs: Vec<SDef>,
  pub imports: Vec<SImport>,
  pub models: Models,
  pub extended: ModuleExtended,
  pub span: Span,
}

fn native(name: &str, flags: Flags) -> Option<Builtin> {
  if flags.disable_pact51 && matches!(name, "hash-poseidon" | "hash-keccak256") {
    return None;
  }
  Builtin::from_name(name)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Special {
  And,
  Or,
  If,
  Enforce,
  WithCapability,
  Suspend,
  Do,
  EnforceOne,
  Try,
  Map,
  Cond,
  CreateUserGuard,
  Pure,
  Error,
}

fn special(name: &str, flags: Flags) -> Option<Special> {
  Some(match name {
    "and" => Special::And,
    "or" => Special::Or,
    "if" => Special::If,
    "enforce" => Special::Enforce,
    "with-capability" => Special::WithCapability,
    "suspend" => Special::Suspend,
    "enforce-one" => Special::EnforceOne,
    "try" => Special::Try,
    "map" => Special::Map,
    "do" => Special::Do,
    "cond" => Special::Cond,
    "create-user-guard" => Special::CreateUserGuard,
    "error" if !flags.disable_pact53 => Special::Error,
    "pure" if !flags.disable_pact53 => Special::Pure,
    _ => return None,
  })
}

const ETA_ARG: &str = ":ijHO1";
const BIND_OBJECT: &str = "#bindObject";

/// An application argument in the reference's parse-tree shape: a binding
/// owns every argument after it, and `map`'s eta expansion adds arguments
/// that have no syntax node.
pub(super) enum ArgSrc<'a> {
  Expr(AstExpr<'a>),
  Bind {
    binding: ast::Binding<'a>,
    body: Vec<ArgSrc<'a>>,
    span: Span,
  },
  Var(&'static str, Span),
  /// `(op a ...)` as `map`'s function: `(lambda (x) (op a ... x))`, with
  /// the injected variable carrying the outer application's span.
  Eta {
    app: ast::App<'a>,
    var_span: Span,
  },
  /// An already-desugared argument injected by threading sugars (`->`, `->>`).
  Lowered(Node),
}

#[derive(Default)]
pub(super) struct DesugarCtx {
  pub extended: ModuleExtended,
  pub locals: BTreeMap<Text, u32>,
  pub fresh_counter: u32,
}

pub(super) struct Desugarer<'a> {
  pub source: SourceText<'a>,
  pub flags: Flags,
  pub options: LowerOptions,
  pub host: &'a dyn Fn(&str) -> Option<HostNativeId>,
  pub host_apply: &'a dyn Fn(HostNativeId, usize) -> Option<HostApply>,
  pub binding: Option<&'a Binding>,
  /// The sites the binding changed so far.
  pub rebound: RefCell<Vec<Rebound>>,
  /// Module-scoped context for opt-in extended types and syntax sugars.
  pub ctx: RefCell<DesugarCtx>,
}

pub(super) fn text(t: Option<SyntaxToken<'_>>) -> Text {
  Text::from(t.map_or("", |t| t.text()))
}

fn string_text(t: Option<SyntaxToken<'_>>) -> Text {
  Text::from(t.and_then(SyntaxToken::string_value).unwrap_or_default())
}

pub(super) fn err<T>(kind: K, span: Span) -> Result<T> {
  Err(LowerError::new(kind, span))
}

pub(super) fn seq(mut nodes: Vec<Node>, span: Span) -> Node {
  let Some(mut acc) = nodes.pop() else {
    return node(Term::Const(Literal::Unit), span);
  };
  while let Some(n) = nodes.pop() {
    acc = node(Term::Seq(Box::new(n), Box::new(acc)), span.clone());
  }
  acc
}

pub(super) fn node(term: Term, span: Span) -> Node {
  let aborts = match &term {
    Term::InvalidNumber(c) => Some(*c),
    Term::Lam(_, body) | Term::Nullary(body) => body.aborts,
    Term::Let(_, a, b) | Term::Seq(a, b) => a.aborts.or(b.aborts),
    Term::App(f, _) => f.aborts,
    Term::Form(_, children) => children.iter().find_map(|c| c.aborts),
    Term::Var(_) | Term::Builtin(_) | Term::Host(_) | Term::Const(_) | Term::List(_) | Term::Object(_) => None,
  };
  Node { term, span, aborts }
}

/// `mkIntegerConstant`'s digits, folded with `digitToInt`.
fn digits(text: &str, acc: Integer) -> std::result::Result<Integer, char> {
  if text.bytes().all(|b| b.is_ascii_digit()) {
    if text.is_empty() {
      return Ok(acc);
    }
    let tail = Integer::parse(text).unwrap_or_default();
    let shift = Integer::ten_pow(u32::try_from(text.len()).unwrap_or(u32::MAX));
    return Ok(&(&acc * &shift) + &tail);
  }
  let bad = text.chars().find(|c| !c.is_ascii_digit()).unwrap_or('?');
  Err(bad)
}

fn split_sign(text: &str) -> (bool, &str) {
  match text.strip_prefix('-') {
    Some(rest) => (true, rest),
    None => (false, text),
  }
}

impl Desugarer<'_> {
  pub(super) fn span(&self, n: SyntaxNode<'_>) -> Span {
    let r = n.byte_range();
    self.span_of(r.start, r.end)
  }

  fn span_of(&self, start: u32, end: u32) -> Span {
    self.source.span(start, end)
  }

  pub(super) fn token_span(&self, t: Option<SyntaxToken<'_>>) -> Span {
    t.map_or_else(Span::default, |t| {
      let start = t.offset();
      let len = u32::try_from(t.text().len()).unwrap_or(0);
      self.span_of(start, start + len)
    })
  }

  /// A namespace token, moved by the binding.
  fn namespace(&self, t: SyntaxToken<'_>) -> NamespaceName {
    let home = NamespaceName(text(Some(t)));
    let Some(target) = self.binding.and_then(|b| b.target(&home)) else {
      return home;
    };
    let head = Head::of(t);
    self.rebound.borrow_mut().push(Rebound {
      start: head.start,
      end: head.end,
      text: target.0.clone(),
    });
    target.clone()
  }

  pub(super) fn module_ref(&self, r: Option<ast::ModuleRef<'_>>) -> ModuleName {
    let (ns, name) = r.map_or((None, None), ast::ModuleRef::parts);
    ModuleName::new(text(name), ns.map(|n| self.namespace(n)))
  }

  /// A string or symbol literal's value, moved by the binding when it names
  /// a bound namespace or a declared name in one.
  fn string(&self, t: Option<SyntaxToken<'_>>) -> Result<Text> {
    let value = string_text(t);
    let (Some(binding), Some(t)) = (self.binding, t) else {
      return Ok(value);
    };
    match binding.literal(&value) {
      LiteralBinding::Unchanged => Ok(value),
      LiteralBinding::Rebound(bound) => {
        let head = Head::of(t);
        self
          .rebound
          .borrow_mut()
          .push(Rebound::string(head.start, head.end, &bound));
        Ok(bound)
      },
      LiteralBinding::Undeclared(namespace) => err(
        K::UndeclaredBoundName {
          namespace,
          literal: value,
        },
        self.token_span(Some(t)),
      ),
    }
  }

  fn bare_var(&self, name: &str, span: Span) -> Node {
    let term = if let Some(b) = native(name, self.flags) {
      Term::Builtin(b)
    } else if let Some(h) = (self.host)(name) {
      Term::Host(h)
    } else {
      match name {
        "constantly" => {
          let arg = |n: &str| SArg {
            name: Text::from(n),
            ty: None,
            span: span.clone(),
          };
          let body = node(Term::Var(PName::Bare(Text::from("#constantlyA1"))), span.clone());
          Term::Lam(vec![arg("#constantlyA1"), arg("#constantlyA2")], Box::new(body))
        },
        "CHARSET_ASCII" => Term::Const(Literal::Integer(Integer::ZERO)),
        "CHARSET_LATIN1" => Term::Const(Literal::Integer(Integer::ONE)),
        _ => Term::Var(PName::Bare(Text::from(name))),
      }
    };
    node(term, span)
  }

  pub(super) fn ty(&self, t: AstType<'_>) -> SType {
    match t {
      AstType::Named(tok) => match tok.text() {
        "integer" => SType::Prim(PrimType::Integer),
        "bool" => SType::Prim(PrimType::Bool),
        "unit" => SType::Prim(PrimType::Unit),
        "guard" | "keyset" => SType::Prim(PrimType::Guard),
        "decimal" => SType::Prim(PrimType::Decimal),
        "time" => SType::Prim(PrimType::Time),
        "string" => SType::Prim(PrimType::String),
        "list" => SType::AnyList,
        "object" => SType::AnyObject,
        _ => SType::Any,
      },
      AstType::List(_) => SType::List(Box::new(t.element().map_or(SType::Any, |e| self.ty(e)))),
      AstType::ModRef(_) => SType::ModRef(t.interfaces().map(|r| self.module_ref(Some(r))).collect()),
      AstType::Schema { head, schema } => {
        let name = match schema.parts() {
          Some(NameParts::Qualified {
            namespace,
            module,
            name,
          }) => TyName::Qualified(
            QualifiedName {
              name: text(Some(name)),
              module: ModuleName::new(text(Some(module)), namespace.map(|n| self.namespace(n))),
            },
            namespace.is_none().then(|| Head::of(module)),
          ),
          Some(NameParts::Bare(n) | NameParts::Dynamic { reference: n, .. }) => TyName::Bare(text(Some(n))),
          None => TyName::Bare(Text::from("")),
        };
        if head.text() == "table" {
          SType::Table(name)
        } else {
          SType::Object(name)
        }
      },
      AstType::App(_) => SType::Any,
    }
  }

  fn param(&self, p: ast::Param<'_>) -> Result<SArg> {
    let name = text(p.name());
    let ty = match p.ty() {
      Some(t) => Some(self.binder_ty(&name, t, self.token_span(p.name()))?),
      None => None,
    };
    Ok(SArg {
      name,
      ty,
      span: self.token_span(p.name()),
    })
  }

  pub(super) fn name(&self, parts: Option<NameParts<'_>>) -> PName {
    match parts {
      Some(NameParts::Bare(t)) => PName::Bare(text(Some(t))),
      Some(NameParts::Qualified {
        namespace,
        module,
        name,
      }) => PName::Qualified(
        QualifiedName {
          name: text(Some(name)),
          module: ModuleName::new(text(Some(module)), namespace.map(|n| self.namespace(n))),
        },
        namespace.is_none().then(|| Head::of(module)),
      ),
      Some(NameParts::Dynamic { reference, name }) => PName::Dynamic {
        name: text(Some(reference)),
        member: text(Some(name)),
      },
      None => PName::Bare(Text::from("")),
    }
  }

  fn literal(&self, e: AstExpr<'_>) -> Result<Term> {
    let literal = match e {
      AstExpr::Integer(i) => {
        let (negative, rest) = split_sign(i.token().map_or("0", |t| t.text()));
        match digits(rest, Integer::ZERO) {
          Ok(n) => Literal::Integer(if negative { -&n } else { n }),
          Err(c) => return Ok(Term::InvalidNumber(c)),
        }
      },
      AstExpr::Decimal(d) => {
        let (whole, frac) = d.parts().map_or(("0", "0"), |(w, f)| (w.text(), f.text()));
        let (negative, whole) = split_sign(whole);
        let mantissa = match digits(whole, Integer::ZERO).and_then(|w| digits(frac, w)) {
          Ok(m) => m,
          Err(c) => return Ok(Term::InvalidNumber(c)),
        };
        let places = u8::try_from(frac.chars().count()).unwrap_or(u8::MAX);
        Literal::Decimal(Decimal::new(places, if negative { -&mantissa } else { mantissa }))
      },
      AstExpr::String(s) => Literal::String(self.string(s.token())?),
      AstExpr::Bool(b) => Literal::Bool(b.value()),
      _ => Literal::Unit,
    };
    Ok(Term::Const(literal))
  }

  pub(super) fn expr(&self, e: AstExpr<'_>) -> Result<Node> {
    kda_pact_syntax::stack::grow(|| self.expr_inner(e))
  }

  pub(super) fn expr_inner(&self, e: AstExpr<'_>) -> Result<Node> {
    let span = self.span(e.syntax());
    Ok(match e {
      AstExpr::Var(v) => match v.parts() {
        Some(NameParts::Bare(t)) => {
          if self.options.syntax_sugars && t.text() == "none" && !self.is_local("none") {
            super::sugar::none_expr(span)
          } else {
            self.bare_var(t.text(), span)
          }
        },
        Some(NameParts::Qualified {
          namespace: None,
          module,
          name,
        }) if self.options.syntax_sugars => {
          if let Some(lit) = self.enum_variant_expr(module.text(), name.text(), span.clone())? {
            lit
          } else {
            node(
              Term::Var(self.name(Some(NameParts::Qualified {
                namespace: None,
                module,
                name,
              }))),
              span,
            )
          }
        },
        parts => node(Term::Var(self.name(parts)), span),
      },
      AstExpr::Integer(_) | AstExpr::Decimal(_) | AstExpr::String(_) | AstExpr::Bool(_) | AstExpr::Unit(_) => {
        node(self.literal(e)?, span)
      },
      AstExpr::List(l) => node(
        Term::List(l.items().map(|x| self.expr(x)).collect::<Result<_>>()?),
        span,
      ),
      AstExpr::Object(o) => {
        let mut fields = Vec::new();
        for entry in o.entries() {
          match entry {
            ObjectEntry::Field(f) => {
              let key = Field(string_text(f.key()));
              let value = match f.value() {
                Some(v) => self.expr(v)?,
                None => node(Term::Const(Literal::Unit), span.clone()),
              };
              fields.push((key, value));
            },
            ObjectEntry::Punned(p) => {
              if !self.options.syntax_sugars {
                return err(
                  K::InvalidSyntax("punned object fields require syntax_sugars"),
                  self.span(p.0),
                );
              }
              let key_text = string_text(p.key());
              let value = self.bare_var(&key_text, self.span(p.0));
              fields.push((Field(key_text), value));
            },
          }
        }
        node(Term::Object(fields), span)
      },
      AstExpr::App(a) => self.app(a.head(), group(a.args(), span.clone()), span)?,
      AstExpr::Let(l) => self.let_expr(l, &span)?,
      AstExpr::Lambda(l) => {
        let args: Vec<SArg> = l.params().map(|p| self.param(p)).collect::<Result<_>>()?;
        let names: Vec<Text> = args.iter().map(|a| a.name.clone()).collect();
        let body = self.with_locals(names, || self.block(l.body(), span.clone()))?;
        if args.is_empty() {
          node(Term::Nullary(Box::new(body)), span)
        } else {
          node(Term::Lam(args, Box::new(body)), span)
        }
      },
      AstExpr::Binding(b) => self.binding(b, Vec::new(), span)?,
      AstExpr::Match(m) => self.match_expr(m, span)?,
    })
  }

  pub(super) fn block<'s>(&self, exprs: impl Iterator<Item = AstExpr<'s>>, span: Span) -> Result<Node> {
    let nodes = exprs.map(|x| self.expr(x)).collect::<Result<Vec<_>>>()?;
    Ok(seq(nodes, span))
  }

  /// `let` and `let*` alike: the body first, then the binders from the
  /// last, each binder taking the whole form's span.
  fn let_expr(&self, l: ast::LetExpr<'_>, span: &Span) -> Result<Node> {
    let binders: Vec<ast::Binder<'_>> = l.binders().collect();
    let names: Vec<Text> = binders
      .iter()
      .map(|b| text(b.param().and_then(ast::Param::name)))
      .collect();
    let mut acc = self.with_locals(names.iter().cloned(), || self.block(l.body(), span.clone()))?;
    let seq_let = l.is_sequential();
    for (idx, b) in binders.into_iter().enumerate().rev() {
      let value = if seq_let && self.options.syntax_sugars {
        self.with_locals(names[..idx].iter().cloned(), || match b.value() {
          Some(v) => self.expr(v),
          None => Ok(node(Term::Const(Literal::Unit), span.clone())),
        })?
      } else {
        match b.value() {
          Some(v) => self.expr(v)?,
          None => node(Term::Const(Literal::Unit), span.clone()),
        }
      };
      let p = b.param();
      let name = text(p.and_then(ast::Param::name));
      let ty = match p.and_then(ast::Param::ty) {
        Some(t) => Some(self.binder_ty(&name, t, self.token_span(p.and_then(ast::Param::name)))?),
        None => None,
      };
      let arg = SArg {
        name,
        ty,
        span: span.clone(),
      };
      acc = node(Term::Let(arg, Box::new(value), Box::new(acc)), span.clone());
    }
    Ok(acc)
  }

  /// `{ 'a := x, 'b := y } body...`: the pairs bind in reverse source
  /// order, the last one outermost.
  fn binding(&self, b: ast::Binding<'_>, body: Vec<ArgSrc<'_>>, span: Span) -> Result<Node> {
    let bound_names: Vec<Text> = b
      .pairs()
      .filter_map(|p| p.param().and_then(ast::Param::name))
      .map(|t| text(Some(t)))
      .collect();
    let body = self.with_locals(bound_names, || {
      body.into_iter().map(|a| self.arg(a)).collect::<Result<Vec<_>>>()
    })?;
    if body.is_empty() {
      return err(K::EmptyBindingBody, span);
    }
    let mut acc = seq(body, span.clone());
    for pair in b.pairs() {
      let arg = match pair.param() {
        Some(p) => self.param(p)?,
        None => SArg {
          name: Text::from(""),
          ty: None,
          span: span.clone(),
        },
      };
      let access_span = if self.flags.disable_pact53 {
        span.clone()
      } else {
        arg.span.clone()
      };
      let field = node(
        Term::Const(Literal::String(string_text(pair.key()))),
        access_span.clone(),
      );
      let object = node(Term::Var(PName::Bare(Text::from(BIND_OBJECT))), span.clone());
      let at = node(Term::Builtin(Builtin::At), access_span.clone());
      let access = node(Term::App(Box::new(at), vec![field, object]), access_span);
      acc = node(Term::Let(arg, Box::new(access), Box::new(acc)), span.clone());
    }
    let object = SArg {
      name: Text::from(BIND_OBJECT),
      ty: None,
      span: span.clone(),
    };
    Ok(node(Term::Lam(vec![object], Box::new(acc)), span))
  }

  pub(super) fn arg(&self, a: ArgSrc<'_>) -> Result<Node> {
    match a {
      ArgSrc::Expr(e) => self.expr(e),
      ArgSrc::Var(name, span) => Ok(self.bare_var(name, span)),
      ArgSrc::Bind { binding, body, span } => self.binding(binding, body, span),
      ArgSrc::Eta { app, var_span } => {
        let span = self.span(app.0);
        let mut args = group(app.args(), span.clone());
        args.push(ArgSrc::Var(ETA_ARG, var_span));
        let body = self.app(app.head(), args, span.clone())?;
        let arg = SArg {
          name: Text::from(ETA_ARG),
          ty: None,
          span: span.clone(),
        };
        Ok(node(Term::Lam(vec![arg], Box::new(body)), span))
      },
      ArgSrc::Lowered(n) => Ok(n),
    }
  }

  pub(super) fn args(&self, args: Vec<ArgSrc<'_>>) -> Result<Vec<Node>> {
    args.into_iter().map(|a| self.arg(a)).collect()
  }

  pub(super) fn app(&self, head: Option<AstExpr<'_>>, args: Vec<ArgSrc<'_>>, span: Span) -> Result<Node> {
    let Some(head) = head else {
      return Ok(node(Term::Const(Literal::Unit), span));
    };
    if let AstExpr::Var(v) = head {
      match v.parts() {
        Some(NameParts::Bare(t)) => {
          return self.special(t.text(), self.span(v.0), args, span);
        },
        Some(NameParts::Qualified {
          namespace: None,
          module,
          name,
        }) if self.options.syntax_sugars && module.text() == "ledger" => {
          return self.ledger_call(name.text(), args, span);
        },
        _ => {},
      }
    }
    let f = self.expr(head)?;
    let args = self.args(args)?;
    // The reference looks at the head to pick an overload, which forces it.
    f.force()?;
    Ok(self.apply(f, args, span))
  }

  /// Applies a lowered head; a native head picks its overload by the number
  /// of arguments.
  pub(super) fn apply(&self, f: Node, args: Vec<Node>, span: Span) -> Node {
    match f.term {
      Term::Builtin(b) => apply_builtin(b, args, span),
      Term::Host(h) => self.apply_host(h, args, span),
      _ => node(Term::App(Box::new(f), args), span),
    }
  }

  /// The host's rewrite of a host native, which takes the application's
  /// span. The reference picks it only when the application is forced, so
  /// the argument it inspects is forced with the application.
  fn apply_host(&self, native: HostNativeId, args: Vec<Node>, span: Span) -> Node {
    let app = |native, args| Term::App(Box::new(node(Term::Host(native), span.clone())), args);
    let Some(rewrite) = (self.host_apply)(native, args.len()) else {
      return node(app(native, args), span);
    };
    let inspected = rewrite.unless_nullary.and_then(|i| args.get(i));
    let aborts = inspected.and_then(|a| a.aborts);
    let term = if inspected.is_some_and(|a| matches!(a.term, Term::Nullary(_))) {
      app(native, args)
    } else {
      let args = args
        .into_iter()
        .enumerate()
        .map(|(i, a)| {
          if rewrite.suspend.contains(&i) {
            let span = a.span.clone();
            node(Term::Nullary(Box::new(a)), span)
          } else {
            a
          }
        })
        .collect();
      app(rewrite.native, args)
    };
    Node { term, span, aborts }
  }

  fn special(&self, name: &str, var_span: Span, args: Vec<ArgSrc<'_>>, span: Span) -> Result<Node> {
    let Some(sf) = special(name, self.flags) else {
      if self.options.syntax_sugars
        && matches!(
          name,
          "when" | "unless" | "->" | "->>" | "some" | "none" | "left" | "right"
        )
        && !self.is_local(name)
      {
        if let Some(node) = self.sugar_special(name, args, span.clone())? {
          return Ok(node);
        }
        unreachable!("sugar_special handles all matched sugar names")
      }
      let f = self.bare_var(name, var_span);
      let args = self.args(args)?;
      return Ok(self.apply(f, args, span));
    };
    let form = |kind, children| Ok(node(Term::Form(kind, children), span.clone()));
    let n = args.len();
    match sf {
      Special::And | Special::Or | Special::Enforce => {
        let kind = match sf {
          Special::And => FormKind::And,
          Special::Or => FormKind::Or,
          _ => FormKind::Enforce,
        };
        if n == 2 {
          form(kind, self.args(args)?)
        } else {
          let f = conditional_lambda(kind, var_span);
          Ok(self.apply(f, self.args(args)?, span))
        }
      },
      Special::If if n == 3 => form(FormKind::If, self.args(args)?),
      Special::If => err(K::InvalidSyntax("if must take three arguments"), span),
      Special::Do if n >= 1 => Ok(seq(self.args(args)?, span)),
      Special::Do => err(K::InvalidSyntax("do form must have at least 1 expression"), span),
      Special::WithCapability if n >= 2 => {
        let mut nodes = self.args(args)?;
        let rest = nodes.split_off(1);
        nodes.push(seq(rest, span.clone()));
        form(FormKind::WithCapability, nodes)
      },
      Special::WithCapability => err(
        K::InvalidSyntax("with-capability must take at least 2 expressions"),
        span,
      ),
      Special::Suspend if n == 1 => {
        let body = self
          .args(args)?
          .pop()
          .unwrap_or_else(|| node(Term::Const(Literal::Unit), span.clone()));
        Ok(node(Term::Nullary(Box::new(body)), span))
      },
      Special::Suspend => err(K::InvalidSyntax("suspend must take only 1 argument"), span),
      Special::EnforceOne if n == 2 => form(FormKind::EnforceOne, self.args(args)?),
      Special::EnforceOne => err(K::InvalidSyntax("enforce-one must take two arguments"), span),
      Special::Try if n == 2 => form(FormKind::Try, self.args(args)?),
      Special::Try => err(K::InvalidSyntax("try must take two arguments"), span),
      Special::CreateUserGuard => match args.as_slice() {
        [ArgSrc::Expr(AstExpr::App(_))] => form(FormKind::CreateUserGuard, self.args(args)?),
        _ => err(
          K::InvalidSyntax("create-user-guard must take one argument, which must be an application"),
          span,
        ),
      },
      Special::Map => {
        let mut args = args;
        if let Some(ArgSrc::Expr(AstExpr::App(app))) = args.first() {
          args[0] = ArgSrc::Eta {
            app: *app,
            var_span: span.clone(),
          };
        }
        let f = self.bare_var(name, var_span);
        Ok(self.apply(f, self.args(args)?, span))
      },
      Special::Cond => self.cond(args, span),
      Special::Error if n == 1 => form(FormKind::Error, self.args(args)?),
      Special::Error => err(K::InvalidSyntax("error must take only 1 argument"), span),
      Special::Pure if n == 1 => form(FormKind::Pure, self.args(args)?),
      Special::Pure => err(K::InvalidSyntax("pure must take only 1 argument"), span),
    }
  }

  /// The last argument is the default and is lowered first; the clauses
  /// before it nest into it from the second-to-last back to the first.
  fn cond(&self, mut args: Vec<ArgSrc<'_>>, span: Span) -> Result<Node> {
    let Some(default) = args.pop() else {
      return err(
        K::InvalidSyntax("cond: expected list of conditions with a default case"),
        span,
      );
    };
    let mut acc = self.arg(default)?;
    while let Some(clause) = args.pop() {
      let ArgSrc::Expr(AstExpr::App(app)) = clause else {
        return err(K::InvalidSyntax("cond: expected application of conditions"), span);
      };
      let clause_span = self.span(app.0);
      let mut body = group(app.args(), clause_span.clone());
      let (Some(head), Some(body), true) = (app.head(), body.pop(), body.is_empty()) else {
        return err(K::InvalidSyntax("cond: expected application of conditions"), span);
      };
      let c = self.expr(head)?;
      let b = self.arg(body)?;
      acc = node(Term::Form(FormKind::If, vec![c, b, acc]), clause_span);
    }
    let cond = node(Term::Builtin(Builtin::Cond), span.clone());
    let thunk = node(Term::Nullary(Box::new(acc)), span.clone());
    Ok(node(Term::App(Box::new(cond), vec![thunk]), span))
  }

  /// `@managed param manager` must name a parameter; the first match's
  /// position is kept.
  fn meta(&self, meta: Option<AstCapMeta<'_>>, args: &[SArg], span: Span) -> Result<SMeta> {
    Ok(match meta {
      None => SMeta::Unmanaged,
      Some(AstCapMeta::Event) => SMeta::Event,
      Some(AstCapMeta::Managed { param: None, .. }) => SMeta::Auto,
      Some(AstCapMeta::Managed {
        param: Some(param),
        manager,
      }) => {
        let param = text(Some(param));
        let Some(index) = args.iter().position(|a| a.name == param) else {
          return err(K::InvalidManagedArg(param), span);
        };
        SMeta::Managed {
          index: u32::try_from(index).unwrap_or(u32::MAX),
          param,
          manager: self.name(manager.and_then(ast::Name::parts)),
        }
      },
    })
  }

  pub(super) fn defun(&self, d: ast::Defun<'_>) -> Result<SDef> {
    let span = self.span(d.0);
    let name = text(d.name());
    let ext_sig = self.signature_ext(d.name(), d.return_type(), d.params())?;
    let param_names: Vec<Text> = ext_sig.sig.args.iter().map(|a| a.name.clone()).collect();
    let body = self.with_locals(param_names, || self.block(d.body(), span.clone()))?;
    let body = if ext_sig.sig.args.is_empty() {
      node(Term::Nullary(Box::new(body)), span.clone())
    } else {
      node(Term::Lam(ext_sig.sig.args.clone(), Box::new(body)), span.clone())
    };
    self.record_fn_ext_types(&name, ext_sig.ext);
    Ok(SDef {
      name,
      span,
      kind: SDefKind::Defun(ext_sig.sig, body),
    })
  }

  pub(super) fn defconst(&self, d: ast::Defconst<'_>) -> Result<SDef> {
    let span = self.span(d.0);
    let value = match d.value() {
      Some(v) => self.expr(v)?,
      None => node(Term::Const(Literal::Unit), span.clone()),
    };
    let name = text(d.name());
    let ty = match d.ty() {
      Some(t) => Some(self.binder_ty(&name, t, self.token_span(d.name()))?),
      None => None,
    };
    Ok(SDef {
      name,
      span,
      kind: SDefKind::Const {
        spec_span: self.token_span(d.name()),
        ty,
        value,
      },
    })
  }

  fn defcap(&self, d: ast::Defcap<'_>) -> Result<SDef> {
    let span = self.span(d.0);
    let name = text(d.name());
    let ext_sig = self.signature_ext(d.name(), d.return_type(), d.params())?;
    let param_names: Vec<Text> = ext_sig.sig.args.iter().map(|a| a.name.clone()).collect();
    let body = self.with_locals(param_names, || self.block(d.body(), span.clone()))?;
    let meta = self.meta(d.meta(), &ext_sig.sig.args, span.clone())?;
    self.record_fn_ext_types(&name, ext_sig.ext);
    Ok(SDef {
      name,
      span,
      kind: SDefKind::Cap(ext_sig.sig, body, meta),
    })
  }

  fn defschema(&self, d: ast::Defschema<'_>) -> Result<SDef> {
    let schema_name = text(d.name());
    let mut fields = BTreeMap::new();
    for f in d.fields() {
      let field_name = text(f.name());
      let st = match f.ty() {
        Some(t) => {
          let (st, et) = self.ty_checked(t)?;
          if let Some(et) = et {
            self.record_schema_field_ext_type(&schema_name, &field_name, et);
          }
          st
        },
        None => SType::Any,
      };
      fields.insert(Field(field_name), st);
    }
    Ok(SDef {
      name: schema_name,
      span: self.span(d.0),
      kind: SDefKind::Schema(fields),
    })
  }

  fn deftable(&self, d: ast::Deftable<'_>) -> SDef {
    SDef {
      name: text(d.name()),
      span: self.span(d.0),
      kind: SDefKind::Table(self.name(d.schema().and_then(ast::Name::parts))),
    }
  }

  /// Each step's legacy entity is rejected before the step is lowered; a
  /// rollback on the last step after all of them.
  fn defpact(&self, d: ast::Defpact<'_>, module: &Text) -> Result<SDef> {
    let span = self.span(d.0);
    let name = text(d.name());
    let qn = || QualifiedName {
      name: name.clone(),
      module: ModuleName::new(module.clone(), None),
    };
    let param_names: Vec<Text> = d.params().map(|p| text(p.name())).collect();
    let mut steps = Vec::new();
    for step in d.steps() {
      let exprs: Vec<AstExpr<'_>> = match step {
        PactStep::Step(s) => s.exprs().collect(),
        PactStep::WithRollback(s) => s.exprs().collect(),
      };
      let rollback = matches!(step, PactStep::WithRollback(_));
      if exprs.len() > 1 + usize::from(rollback) {
        return err(K::EntityNotAllowedInDefPact(qn()), span);
      }
      let mut nodes = self
        .with_locals(param_names.iter().cloned(), || {
          exprs.into_iter().map(|e| self.expr(e)).collect::<Result<Vec<_>>>()
        })?
        .into_iter();
      let unit = || node(Term::Const(Literal::Unit), span.clone());
      let first = nodes.next().unwrap_or_else(unit);
      steps.push(if rollback {
        SStep::WithRollback(first, nodes.next().unwrap_or_else(unit))
      } else {
        SStep::Step(first)
      });
    }
    // Checking the last step for a rollback forces it.
    match steps.last() {
      Some(SStep::Step(b)) => b.force()?,
      Some(SStep::WithRollback(b, rb)) => {
        b.force()?;
        rb.force()?;
      },
      None => {},
    }
    if matches!(steps.last(), Some(SStep::WithRollback(..))) {
      return err(K::LastStepWithRollback(qn()), span);
    }
    let ext_sig = self.signature_ext(d.name(), d.return_type(), d.params())?;
    self.record_fn_ext_types(&name, ext_sig.ext);
    Ok(SDef {
      name,
      span,
      kind: SDefKind::Pact(ext_sig.sig, steps),
    })
  }

  pub(super) fn import(&self, u: ast::Use<'_>) -> Result<SImport> {
    let span = self.span(u.0);
    let hash = match u.hash() {
      None => None,
      Some(t) => Some(parse_hash(string_text(Some(t)), span.clone())?),
    };
    Ok(SImport {
      import: Import {
        module: self.module_ref(u.module()),
        hash,
        imported: u.imports().map(|names| names.map(|n| text(Some(n))).collect()),
      },
      span,
    })
  }

  pub(super) fn module(&self, m: ast::Module<'_>) -> Result<SModule> {
    let span = self.span(m.0);
    let name = text(m.name());
    let governance = match m.governance() {
      Some(t) if t.kind() == kda_pact_syntax::SyntaxKind::Ident => SGov::Cap(text(Some(t))),
      t => SGov::KeySet(self.string(t)?),
    };
    let mut imports = Vec::new();
    let mut blessed = BTreeSet::new();
    let mut implements = Vec::new();
    for item in m.items() {
      match item {
        ModuleItem::Use(u) => imports.push(self.import(u)?),
        ModuleItem::Implements(i) => implements.push(self.module_ref(i.interface())),
        ModuleItem::Bless(b) => {
          blessed.insert(parse_hash(string_text(b.hash()), self.span(b.0))?);
        },
        _ => {},
      }
    }
    if self.options.syntax_sugars {
      self.prepass_module(m)?;
    }
    let mut defs = Vec::new();
    for item in m.items() {
      match item {
        ModuleItem::Defun(d) => defs.push(self.defun(d)?),
        ModuleItem::Defcap(d) => defs.push(self.defcap(d)?),
        ModuleItem::Defconst(d) => defs.push(self.defconst(d)?),
        ModuleItem::Defschema(d) => defs.push(self.defschema(d)?),
        ModuleItem::Deftable(d) => defs.push(self.deftable(d)),
        ModuleItem::Defpact(d) => defs.push(self.defpact(d, &name)?),
        ModuleItem::Defcircuit(d) => defs.push(self.defcircuit(d)?),
        ModuleItem::Definit(d) => defs.push(self.definit(d)?),
        ModuleItem::Defledger(d) => defs.extend(self.defledger(d)?),
        ModuleItem::Defenum(d) => {
          if !self.options.syntax_sugars {
            return err(K::InvalidSyntax("defenum requires syntax_sugars"), self.span(d.0));
          }
        },
        ModuleItem::Use(_) | ModuleItem::Implements(_) | ModuleItem::Bless(_) => {},
      }
    }
    let extended = std::mem::take(&mut self.ctx.borrow_mut().extended);
    Ok(SModule {
      name,
      governance,
      defs,
      blessed,
      imports,
      implements,
      models: self.module_models(m),
      extended,
      span,
    })
  }

  pub(super) fn interface(&self, i: ast::Interface<'_>) -> Result<SInterface> {
    let span = self.span(i.0);
    let mut imports = Vec::new();
    for item in i.items() {
      if let ModuleItem::Use(u) = item {
        imports.push(self.import(u)?);
      }
    }
    let mut defs = Vec::new();
    for item in i.items() {
      defs.push(match item {
        ModuleItem::Defun(d) => SDef {
          name: text(d.name()),
          span: self.span(d.0),
          kind: SDefKind::IfDefun(self.interface_signature(d.name(), d.return_type(), d.params())?),
        },
        ModuleItem::Defcap(d) => {
          let span = self.span(d.0);
          let sig = self.interface_signature(d.name(), d.return_type(), d.params())?;
          let meta = self.meta(d.meta(), &sig.args, span.clone())?;
          SDef {
            name: text(d.name()),
            span,
            kind: SDefKind::IfCap(sig, meta),
          }
        },
        ModuleItem::Defpact(d) => SDef {
          name: text(d.name()),
          span: self.span(d.0),
          kind: SDefKind::IfPact(self.interface_signature(d.name(), d.return_type(), d.params())?),
        },
        ModuleItem::Defconst(d) => self.defconst(d)?,
        ModuleItem::Defschema(d) => self.defschema(d)?,
        ModuleItem::Deftable(_)
        | ModuleItem::Defcircuit(_)
        | ModuleItem::Defledger(_)
        | ModuleItem::Definit(_)
        | ModuleItem::Defenum(_)
        | ModuleItem::Use(_)
        | ModuleItem::Implements(_)
        | ModuleItem::Bless(_) => continue,
      });
    }
    Ok(SInterface {
      name: text(i.name()),
      defs,
      imports,
      models: self.interface_models(i),
      extended: std::mem::take(&mut self.ctx.borrow_mut().extended),
      span,
    })
  }

  fn interface_signature<'s>(
    &self,
    name: Option<SyntaxToken<'s>>,
    ret: Option<ast::Type<'s>>,
    params: impl Iterator<Item = ast::Param<'s>>,
  ) -> Result<Signature> {
    let ext_sig = self.signature_ext(name, ret, params)?;
    self.record_fn_ext_types(&text(name), ext_sig.ext);
    Ok(ext_sig.sig)
  }
}

fn parse_hash(t: Text, span: Span) -> Result<ModuleHash> {
  match PactHash::parse(&t) {
    Some(h) => Ok(ModuleHash(Hash(std::sync::Arc::from(&h.as_bytes()[..])))),
    None => err(K::InvalidBlessedHash(t), span),
  }
}

/// Groups syntax arguments into the reference's shape: a binding takes
/// every argument after it as its body.
pub(super) fn group<'a>(args: impl Iterator<Item = AstExpr<'a>>, span: Span) -> Vec<ArgSrc<'a>> {
  let mut args: Vec<AstExpr<'a>> = args.collect();
  let mut out = Vec::new();
  let mut tail: Option<(ast::Binding<'a>, Vec<AstExpr<'a>>)> = None;
  if let Some(k) = args.iter().position(|a| matches!(a, AstExpr::Binding(_))) {
    let rest = args.split_off(k + 1);
    if let Some(AstExpr::Binding(b)) = args.pop() {
      tail = Some((b, rest));
    }
  }
  out.extend(args.into_iter().map(ArgSrc::Expr));
  if let Some((binding, rest)) = tail {
    out.push(ArgSrc::Bind {
      binding,
      body: group(rest.into_iter(), span.clone()),
      span,
    });
  }
  out
}

/// `(and a b c)` and friends with other than two arguments: an application
/// of `(lambda (#condArg1:bool #condArg2:bool) (and #condArg1 #condArg2))`.
fn conditional_lambda(kind: FormKind, span: Span) -> Node {
  let arg = |n: &str| SArg {
    name: Text::from(n),
    ty: Some(SType::Prim(PrimType::Bool)),
    span: span.clone(),
  };
  let var = |n: &str| node(Term::Var(PName::Bare(Text::from(n))), span.clone());
  let body = node(Term::Form(kind, vec![var("#condArg1"), var("#condArg2")]), span.clone());
  node(
    Term::Lam(vec![arg("#condArg1"), arg("#condArg2")], Box::new(body)),
    span,
  )
}

/// A core native applied to `args`, as the overload for their number; the
/// native takes the application's span.
pub(super) fn apply_builtin(b: Builtin, args: Vec<Node>, span: Span) -> Node {
  let b = b.for_arity(args.len());
  let args = if b.takes_arguments_as_list() {
    vec![node(Term::List(args), span.clone())]
  } else {
    args
  };
  node(Term::App(Box::new(node(Term::Builtin(b), span.clone())), args), span)
}

//! What one file declares and refers to, read from its syntax tree.
//!
//! Lowering resolves names only for code that parses, and stops at the
//! first error; an editor needs every name it can find in code that is
//! half written. This model walks the error-tolerant tree instead, with
//! lowering's lookup order (natives, then locals, then the module's own
//! members), and leaves names it cannot settle within the file (imports,
//! other modules' members) for the workspace to resolve.

use std::collections::BTreeMap;
use std::hash::{Hash as _, Hasher as _};
use std::ops::Range;
use std::sync::Arc;

use kda_pact_ir::Builtin;
use kda_pact_repl::ReplNative;
use kda_pact_syntax::ast::{
  App, Binding, Defcap, Defcircuit, Defconst, Defenum, Definit, Defledger, Defpact, Defschema, Deftable, Defun, Expr,
  Interface, Item, LambdaExpr, LetExpr, Module, ModuleItem, ModuleRef, Name, NameParts, ObjectEntry, PactStep, Param,
  SourceFile, SyntaxNode, SyntaxToken, Type, Use,
};
use kda_pact_syntax::{Entry, Parse, ParseOptions, SyntaxKind as K, parse_with};

use crate::docs;
use crate::lines::{Lines, to_u32};

pub(crate) type Span = Range<u32>;

/// A module name as written, the namespace only when it is spelled out or
/// set by a literal `(namespace ...)` before the module.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ModName {
  pub(crate) namespace: Option<String>,
  pub(crate) name: String,
}

impl std::fmt::Display for ModName {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match &self.namespace {
      Some(ns) => write!(f, "{ns}.{}", self.name),
      None => f.write_str(&self.name),
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DefKind {
  Defun,
  Defcap,
  Defconst,
  Defschema,
  Deftable,
  Defpact,
  Defcircuit,
  Defledger,
  Definit,
  Defenum,
}

impl DefKind {
  pub(crate) fn keyword(self) -> &'static str {
    match self {
      Self::Defun => "defun",
      Self::Defcap => "defcap",
      Self::Defconst => "defconst",
      Self::Defschema => "defschema",
      Self::Deftable => "deftable",
      Self::Defpact => "defpact",
      Self::Defcircuit => "defcircuit",
      Self::Defledger => "defledger",
      Self::Definit => "definit",
      Self::Defenum => "defenum",
    }
  }
}

#[derive(Clone, Debug)]
pub(crate) struct Typed {
  pub(crate) name: String,
  pub(crate) ty: Option<String>,
  pub(crate) span: Span,
}

/// A module member, or a top-level `defun` or `defconst` of a REPL script.
#[derive(Clone, Debug)]
pub(crate) struct Def {
  pub(crate) name: String,
  pub(crate) kind: DefKind,
  pub(crate) module: Option<u32>,
  pub(crate) name_span: Span,
  pub(crate) span: Span,
  /// Parameters, or a schema's fields.
  pub(crate) params: Vec<Typed>,
  /// The return type, a constant's type, or a table's schema.
  pub(crate) ty: Option<String>,
  pub(crate) docs: Option<String>,
  /// `@managed ...` or `@event`.
  pub(crate) meta: Option<String>,
  /// Where an `@doc` annotation goes: after the parameters, the type or
  /// the value.
  pub(crate) doc_at: u32,
  /// The capabilities the body requires with `require-capability`, by the
  /// name the capability is applied as.
  pub(crate) requires: Vec<String>,
  /// The capabilities the body acquires with `with-capability`, by the name
  /// the capability is applied as: what a signer scopes its signature to.
  pub(crate) acquires: Vec<String>,
  /// The capabilities a `defcap` composes with `compose-capability`.
  pub(crate) composes: Vec<String>,
  /// For a `defpact`: each `(step_span, has_rollback)` in step order.
  pub(crate) steps: Vec<(Span, bool)>,
  /// Whether the body writes a table itself (`insert`, `update`, `write`).
  pub(crate) writes: bool,
  /// A constant's value.
  pub(crate) value: Option<Span>,
}

#[derive(Clone, Debug)]
pub(crate) struct ModuleDecl {
  pub(crate) name: ModName,
  pub(crate) interface: bool,
  pub(crate) name_span: Span,
  pub(crate) span: Span,
  pub(crate) docs: Option<String>,
  pub(crate) governance: Option<String>,
  pub(crate) defs: Range<u32>,
  /// The interfaces it implements, with the span of each name.
  pub(crate) implements: Vec<(ModName, Span)>,
  /// Where a new member or `use` goes: the start of the first item, or the
  /// closing parenthesis.
  pub(crate) items_at: u32,
  /// Whether it or a member carries an `@model` annotation.
  pub(crate) has_models: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct UseDecl {
  pub(crate) module: ModName,
  /// `None` imports everything.
  pub(crate) imports: Option<Vec<Typed>>,
  /// The module the `use` is in, `None` at top level.
  pub(crate) owner: Option<u32>,
  pub(crate) at: u32,
  pub(crate) span: Span,
  /// Whether a module hash is pinned, which makes the `use` a check of its
  /// own.
  pub(crate) hashed: bool,
  /// The `[...]` list.
  pub(crate) list: Option<Span>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LocalKind {
  Param,
  Let,
  Lambda,
  Bind,
}

#[derive(Clone, Debug)]
pub(crate) struct Local {
  pub(crate) name: String,
  pub(crate) kind: LocalKind,
  pub(crate) span: Span,
  /// Where the local is visible.
  pub(crate) scope: Span,
  pub(crate) ty: Option<String>,
  /// The interfaces of a `module{...}` annotation, for `local::member`.
  pub(crate) interfaces: Vec<ModName>,
  /// The definition a parameter belongs to.
  pub(crate) def: Option<u32>,
  /// A `let` binder `(name value)`, or a binding pair `'field := name`.
  pub(crate) binder: Option<Span>,
  /// A `let` binder's value.
  pub(crate) value: Option<Span>,
}

/// What a local hides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shadowed {
  Local(u32),
  Def(u32),
}

/// A keyset name in a string: defined by `define-keyset`, or referred to
/// by a module's governance, `keyset-ref-guard`, `enforce-keyset` or
/// `describe-keyset`.
#[derive(Clone, Debug)]
pub(crate) struct KeysetRef {
  /// The string token, quotes included.
  pub(crate) span: Span,
  pub(crate) name: String,
  pub(crate) define: bool,
}

/// What a name token refers to, as far as the file alone decides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
  Local(u32),
  Def(u32),
  Native,
  /// A primitive type name in an annotation.
  TypeName,
  Namespace,
  Module(ModName),
  /// `module.member`.
  Member(ModName),
  /// A bare name that is not local nor the module's own: an import, a
  /// module used as a value, or nothing. `owner` is the enclosing module.
  Global {
    owner: Option<u32>,
  },
  /// The member in `local::member`.
  Dynamic(u32),
}

#[derive(Clone, Debug)]
pub(crate) struct Ref {
  pub(crate) span: Span,
  pub(crate) target: Target,
  /// True when this reference comes from a punned object field (`{ 'x }`),
  /// whose `span` covers the identifier bytes after `'`.
  pub(crate) punned: bool,
}

pub(crate) struct FileModel {
  pub(crate) text: Arc<str>,
  pub(crate) parse: Parse,
  pub(crate) parse_options: ParseOptions,
  pub(crate) lines: Lines,
  pub(crate) script: bool,
  pub(crate) modules: Vec<ModuleDecl>,
  pub(crate) defs: Vec<Def>,
  pub(crate) locals: Vec<Local>,
  /// In source order.
  pub(crate) refs: Vec<Ref>,
  pub(crate) uses: Vec<UseDecl>,
  /// `(load "path")` with a literal path: the string's span and the path.
  pub(crate) loads: Vec<(Span, String)>,
  pub(crate) shadows: Vec<(u32, Shadowed)>,
  pub(crate) keysets: Vec<KeysetRef>,
  /// `(with-capability (CAP ...) body)`: the form and the capability's
  /// name as written.
  pub(crate) acquired: Vec<(Span, String)>,
  /// Every name the file refers to, sorted, each once: which files can
  /// mention a symbol at all.
  pub(crate) names: Box<[Box<str>]>,
  /// Fingerprint of the file's exported interface (modules, interfaces,
  /// signatures, schemas, caps, uses, loads, `@model` annotations — and body
  /// tokens only for unannotated definitions). Enables early-cutoff dependency
  /// validation: whitespace, comment, and typed-body edits do not invalidate
  /// dependents.
  pub(crate) interface_hash: u64,
  /// Whether the source lexically references `zk.*` or `(use zk ...)`.
  pub(crate) uses_zk: bool,
  /// Whether any `@model` block contains a target/ZK directive.
  pub(crate) has_target_directives: bool,
  /// Fast `(module_idx, def_name) -> def_idx` lookup table.
  defs_by_name: BTreeMap<(Option<u32>, Box<str>), u32>,
}

impl FileModel {
  /// The model of `text` under strict Pact 5.4.1 parsing; `namespace` is the
  /// one it is written in when no literal `(namespace ...)` says, as for a
  /// package's sources.
  pub(crate) fn new(text: Arc<str>, script: bool, namespace: Option<String>) -> Self {
    Self::new_with(text, script, namespace, ParseOptions::default())
  }

  /// The model of `text` parsed under explicit [`ParseOptions`].
  pub(crate) fn new_with(
    text: Arc<str>,
    script: bool,
    namespace: Option<String>,
    parse_options: ParseOptions,
  ) -> Self {
    let parsed = parse_with(&text, if script { Entry::Repl } else { Entry::Program }, parse_options);
    let lines = Lines::new(&text);
    let mut b = Builder {
      script,
      parse_options,
      current: None,
      modules: Vec::new(),
      defs: Vec::new(),
      locals: Vec::new(),
      refs: Vec::new(),
      uses: Vec::new(),
      loads: Vec::new(),
      shadows: Vec::new(),
      keysets: Vec::new(),
      acquired: Vec::new(),
      scope: Vec::new(),
      own: BTreeMap::new(),
      top: BTreeMap::new(),
      module: None,
      namespace,
    };
    b.source_file(SourceFile::new(&text, &parsed));
    let Builder {
      modules,
      defs,
      locals,
      mut refs,
      uses,
      loads,
      shadows,
      keysets,
      acquired,
      ..
    } = b;
    refs.sort_by_key(|r| r.span.start);
    let mut names: Vec<Box<str>> = refs
      .iter()
      .filter_map(|r| text.get(r.span.start as usize..r.span.end as usize))
      .map(Box::from)
      .collect();
    names.sort_unstable();
    names.dedup();
    let mut defs_by_name = BTreeMap::new();
    for (i, d) in defs.iter().enumerate() {
      defs_by_name
        .entry((d.module, d.name.as_str().into()))
        .or_insert_with(|| to_u32(i));
    }
    let uses_zk = kda_pact_target::module_uses_zk(&text);
    let has_target_directives =
      subtree_has_model(SyntaxNode::root(&text, &parsed), model_annotation_has_target_directives);
    let mut model = Self {
      shadows,
      keysets,
      acquired,
      names: names.into_boxed_slice(),
      interface_hash: 0,
      uses_zk,
      has_target_directives,
      defs_by_name,
      parse: parsed,
      parse_options,
      lines,
      script,
      modules,
      defs,
      locals,
      refs,
      uses,
      loads,
      text,
    };
    model.interface_hash = compute_interface_hash(&model);
    model
  }

  /// Whether the file refers to anything by the name `name`.
  pub(crate) fn mentions(&self, name: &str) -> bool {
    self.names.binary_search_by(|n| (**n).cmp(name)).is_ok()
  }

  pub(crate) fn root(&self) -> SyntaxNode<'_> {
    SyntaxNode::root(&self.text, &self.parse)
  }

  pub(crate) fn slice(&self, span: &Span) -> &str {
    self
      .text
      .get(span.start as usize..span.end as usize)
      .unwrap_or_default()
  }

  pub(crate) fn range(&self, span: &Span) -> lsp_types::Range {
    self.lines.range(&self.text, span.clone())
  }

  pub(crate) fn offset(&self, pos: lsp_types::Position) -> u32 {
    self.lines.offset(&self.text, pos)
  }

  /// The significant token at `offset`, or the name ending there when the
  /// cursor sits right after one.
  pub(crate) fn token_at(&self, offset: u32) -> Option<SyntaxToken<'_>> {
    let tokens = &self.parse.tokens;
    let i = tokens.starts.partition_point(|&s| s <= offset).checked_sub(1)?;
    let token = |index: usize| SyntaxToken {
      src: &self.text,
      parse: &self.parse,
      index: to_u32(index),
    };
    let name_like = |k: K| {
      !k.is_trivia()
        && !matches!(
          k,
          K::LParen | K::RParen | K::LBracket | K::RBracket | K::LBrace | K::RBrace
        )
    };
    if i < tokens.len() && name_like(tokens.kinds[i]) {
      return Some(token(i));
    }
    if i > 0 && tokens.starts[i] == offset && name_like(tokens.kinds[i - 1]) {
      return Some(token(i - 1));
    }
    (i < tokens.len() && !tokens.kinds[i].is_trivia()).then(|| token(i))
  }

  /// The reference covering the token at `offset`.
  pub(crate) fn ref_at(&self, offset: u32) -> Option<&Ref> {
    let token = self.token_at(offset)?;
    let start = token.offset();
    let i = self.refs.partition_point(|r| r.span.start < start);
    if let Some(r) = self.refs.get(i).filter(|r| r.span.start == start) {
      return Some(r);
    }
    if token.kind() == K::Tick {
      let ident_start = start + 1;
      let j = self.refs.partition_point(|r| r.span.start < ident_start);
      return self
        .refs
        .get(j)
        .filter(|r| r.punned && r.span.start == ident_start);
    }
    None
  }

  /// Whether `span` is a punned object-field reference (`{ 'x }`).
  pub(crate) fn is_punned_ref(&self, span: &Span) -> bool {
    let i = self.refs.partition_point(|r| r.span.start < span.start);
    self
      .refs
      .get(i)
      .is_some_and(|r| r.punned && r.span == *span)
  }

  /// Whether the `K::Tick` token starting at `tick_start` is a punned object field.
  pub(crate) fn is_punned_tick_at(&self, tick_start: u32) -> bool {
    let ident_start = tick_start + 1;
    let i = self.refs.partition_point(|r| r.span.start < ident_start);
    self
      .refs
      .get(i)
      .is_some_and(|r| r.punned && r.span.start == ident_start)
  }

  /// The definition `offset` is inside.
  pub(crate) fn def_at(&self, offset: u32) -> Option<u32> {
    self
      .defs
      .iter()
      .position(|d| d.span.start <= offset && offset < d.span.end)
      .map(to_u32)
  }

  /// The definition whose name is the token at `offset`.
  pub(crate) fn def_named_at(&self, offset: u32) -> Option<u32> {
    let start = self.token_at(offset)?.offset();
    self.defs.iter().position(|d| d.name_span.start == start).map(to_u32)
  }

  pub(crate) fn local_named_at(&self, offset: u32) -> Option<u32> {
    let start = self.token_at(offset)?.offset();
    self.locals.iter().position(|l| l.span.start == start).map(to_u32)
  }

  pub(crate) fn module_named_at(&self, offset: u32) -> Option<u32> {
    let start = self.token_at(offset)?.offset();
    self.modules.iter().position(|m| m.name_span.start == start).map(to_u32)
  }

  pub(crate) fn module_at(&self, offset: u32) -> Option<u32> {
    self
      .modules
      .iter()
      .position(|m| m.span.start < offset && offset <= m.span.end)
      .map(to_u32)
  }

  /// The locals visible at `offset`, innermost first, each name once.
  pub(crate) fn locals_at(&self, offset: u32) -> Vec<u32> {
    let mut found: Vec<u32> = Vec::new();
    for (i, l) in self.locals.iter().enumerate().rev() {
      if l.scope.start <= offset
        && offset <= l.scope.end
        && !found.iter().any(|&f| self.locals[f as usize].name == l.name)
      {
        found.push(to_u32(i));
      }
    }
    found.sort_by_key(|&i| std::cmp::Reverse(self.locals[i as usize].scope.start));
    found
  }

  /// The member `name` of the file's module `module`, or the script's own
  /// top-level definition when `module` is `None`.
  pub(crate) fn def_in(&self, module: Option<u32>, name: &str) -> Option<u32> {
    self.defs_by_name.get(&(module, name.into())).copied()
  }
}

fn compute_interface_hash(model: &FileModel) -> u64 {
  let text = &model.text;
  let parsed = &model.parse;
  let mut h = std::hash::DefaultHasher::new();
  model.script.hash(&mut h);
  model.parse_options.extended_types.hash(&mut h);
  model.parse_options.syntax_sugars.hash(&mut h);
  (!parsed.errors.is_empty()).hash(&mut h);
  for m in &model.modules {
    m.name.namespace.hash(&mut h);
    m.name.name.hash(&mut h);
    m.interface.hash(&mut h);
    m.governance.hash(&mut h);
    for (imp, _) in &m.implements {
      imp.namespace.hash(&mut h);
      imp.name.hash(&mut h);
    }
  }
  for d in &model.defs {
    d.module.hash(&mut h);
    (d.kind as u8).hash(&mut h);
    d.name.hash(&mut h);
    d.ty.hash(&mut h);
    d.meta.hash(&mut h);
    if let Some(val) = &d.value {
      hash_non_trivia_tokens(text, parsed, val, &mut h);
    }
    for p in &d.params {
      p.name.hash(&mut h);
      p.ty.hash(&mut h);
    }
    // If a definition lacks explicit type annotations, its body affects its
    // inferred type in downstream modules, so hash its non-trivia tokens.
    let unannotated = match d.kind {
      DefKind::Defun | DefKind::Defpact | DefKind::Defcircuit | DefKind::Definit => {
        d.ty.is_none() || d.params.iter().any(|p| p.ty.is_none())
      },
      DefKind::Defcap => d.params.iter().any(|p| p.ty.is_none()),
      DefKind::Defconst => d.ty.is_none(),
      DefKind::Defschema | DefKind::Deftable | DefKind::Defledger | DefKind::Defenum => false,
    };
    if unannotated {
      hash_non_trivia_tokens(text, parsed, &d.span, &mut h);
    }
  }
  for u in &model.uses {
    u.owner.hash(&mut h);
    u.module.namespace.hash(&mut h);
    u.module.name.hash(&mut h);
    if let Some(imports) = &u.imports {
      imports.len().hash(&mut h);
      for item in imports {
        item.name.hash(&mut h);
      }
    }
  }
  for (_, path) in &model.loads {
    path.hash(&mut h);
  }
  hash_model_annotations(SyntaxNode::root(text, parsed), None, text, parsed, &mut h);
  h.finish()
}

fn hash_model_annotations(
  node: SyntaxNode<'_>,
  owner: Option<&str>,
  text: &str,
  parsed: &Parse,
  h: &mut impl std::hash::Hasher,
) {
  let current_owner = match node.kind() {
    K::Module
    | K::Interface
    | K::Defun
    | K::Defcap
    | K::Defconst
    | K::Defschema
    | K::Deftable
    | K::Defpact
    | K::Defcircuit
    | K::Defledger
    | K::Definit
    | K::Defenum => node.token(K::Ident).map(SyntaxToken::text).or(owner),
    _ => owner,
  };
  if node.kind() == K::ModelAnnotation {
    (K::ModelAnnotation as u16).hash(h);
    current_owner.hash(h);
    hash_non_trivia_tokens(text, parsed, &node.byte_range(), h);
    return;
  }
  for child in node.child_nodes() {
    hash_model_annotations(child, current_owner, text, parsed, h);
  }
}

fn is_target_directive_prop(node: SyntaxNode<'_>) -> bool {
  if node.kind() != K::PropSeq {
    return false;
  }
  let Some(head_node) = node.child_nodes().next() else {
    return false;
  };
  if head_node.kind() != K::PropAtom {
    return false;
  }
  let mut tokens = head_node.tokens().filter(|t| !t.kind().is_trivia());
  let Some(first) = tokens.next() else {
    return false;
  };
  first.kind() == K::Ident && tokens.next().is_none() && kda_pact_verify::is_target_directive(first.text())
}

fn is_comma_prop(node: SyntaxNode<'_>) -> bool {
  if node.kind() != K::PropAtom {
    return false;
  }
  let mut tokens = node.tokens().filter(|t| !t.kind().is_trivia());
  matches!(tokens.next(), Some(t) if t.kind() == K::Comma) && tokens.next().is_none()
}

/// Whether a `@model` annotation contains any non-target-directive item that
/// SMT verification should check (including malformed forms).
fn model_annotation_has_verification_items(ann: SyntaxNode<'_>) -> bool {
  ann
    .child_nodes()
    .any(|child| !is_comma_prop(child) && !is_target_directive_prop(child))
}

/// Whether a `@model` annotation contains at least one target/ZK directive.
fn model_annotation_has_target_directives(ann: SyntaxNode<'_>) -> bool {
  ann.child_nodes().any(is_target_directive_prop)
}

fn subtree_has_model(node: SyntaxNode<'_>, pred: fn(SyntaxNode<'_>) -> bool) -> bool {
  if node.kind() == K::ModelAnnotation {
    return pred(node);
  }
  node.child_nodes().any(|c| subtree_has_model(c, pred))
}

fn hash_non_trivia_tokens(text: &str, parsed: &Parse, range: &Span, h: &mut impl std::hash::Hasher) {
  let tokens = &parsed.tokens;
  let mut i = tokens.starts.partition_point(|&s| s < range.start);
  while i < tokens.len() && tokens.starts[i] < range.end {
    let kind = tokens.kinds[i];
    if !kind.is_trivia() {
      let start = tokens.starts[i] as usize;
      let end = tokens.starts[i + 1] as usize;
      (kind as u16).hash(h);
      if let Some(tok) = text.get(start..end) {
        tok.hash(h);
      }
    }
    i += 1;
  }
}

pub(crate) fn is_native(name: &str, script: bool) -> bool {
  Builtin::from_name(name).is_some()
    || (script && ReplNative::by_name(name).is_some())
    || docs::is_core(name)
    || matches!(
      name,
      "and"
        | "or"
        | "if"
        | "enforce"
        | "with-capability"
        | "suspend"
        | "enforce-one"
        | "try"
        | "map"
        | "do"
        | "cond"
        | "create-user-guard"
        | "error"
        | "pure"
    )
}

fn is_model_keyword(name: &str) -> bool {
  matches!(
    name,
    "property"
      | "invariant"
      | "defproperty"
      | "forall"
      | "exists"
      | "let"
      | "result"
      | "column-delta"
      | "column-written"
      | "row-enforced"
      | "authorized-by"
      | "row-read"
      | "row-written"
      | "row-read-count"
      | "row-written-count"
      | "cell-delta"
      | "table-written"
      | "table-read"
      | "when"
      | "and"
      | "or"
      | "not"
      | "implies"
      | "if"
      | "distinct"
      | "where"
      | "abort"
      | "success"
  )
}

fn span(node: SyntaxNode<'_>) -> Span {
  node.byte_range()
}

fn token_span(t: SyntaxToken<'_>) -> Span {
  let start = t.offset();
  start..start + to_u32(t.text().len())
}

fn type_text(ty: Option<Type<'_>>) -> Option<String> {
  ty.map(|t| match t {
    Type::Named(t) => t.text().to_owned(),
    Type::List(n) | Type::ModRef(n) => n.text().to_owned(),
    Type::Schema { head, schema } => format!("{}{{{}}}", head.text(), schema.0.text()),
    Type::App(a) => a.0.text().to_owned(),
  })
}

fn mod_name(r: ModuleRef<'_>) -> Option<ModName> {
  let (ns, name) = r.parts();
  Some(ModName {
    namespace: ns.map(|t| t.text().to_owned()),
    name: name?.text().to_owned(),
  })
}

fn doc_text(t: Option<SyntaxToken<'_>>) -> Option<String> {
  t.and_then(SyntaxToken::string_value)
}

/// Where a new member or `use` goes in a module: the start of its first
/// item, or its closing parenthesis.
pub(crate) fn is_sugar_form(name: &str) -> bool {
  matches!(
    name,
    "when" | "unless" | "->" | "->>" | "some" | "none" | "left" | "right"
  )
}

pub(crate) fn is_ledger_op(name: &str) -> bool {
  matches!(
    name,
    "read" | "set" | "inc" | "spend!" | "commit!" | "get" | "put" | "has?"
  )
}

fn items_at(node: SyntaxNode<'_>) -> u32 {
  node
    .child_nodes()
    .find(|n| {
      matches!(
        n.kind(),
        K::Use
          | K::Implements
          | K::Bless
          | K::Defun
          | K::Defcap
          | K::Defconst
          | K::Defschema
          | K::Deftable
          | K::Defpact
          | K::Defcircuit
          | K::Defledger
          | K::Definit
          | K::Defenum
      )
    })
    .map_or_else(
      || node.token(K::RParen).map_or(span(node).end, SyntaxToken::offset),
      |n| span(n).start,
    )
}

struct Builder {
  script: bool,
  parse_options: ParseOptions,
  shadows: Vec<(u32, Shadowed)>,
  keysets: Vec<KeysetRef>,
  acquired: Vec<(Span, String)>,
  /// The definition whose body is being walked.
  current: Option<u32>,
  modules: Vec<ModuleDecl>,
  defs: Vec<Def>,
  locals: Vec<Local>,
  refs: Vec<Ref>,
  uses: Vec<UseDecl>,
  loads: Vec<(Span, String)>,
  /// Locals in scope, innermost last.
  scope: Vec<u32>,
  /// The current module's members by name.
  own: BTreeMap<String, u32>,
  /// A script's top-level definitions by name.
  top: BTreeMap<String, u32>,
  module: Option<u32>,
  namespace: Option<String>,
}

impl Builder {
  fn reference(&mut self, t: SyntaxToken<'_>, target: Target) {
    self.refs.push(Ref {
      span: token_span(t),
      target,
      punned: false,
    });
  }

  fn punned_reference(&mut self, key: SyntaxToken<'_>, target: Target) {
    let start = key.offset() + 1;
    let end = key.offset() + to_u32(key.text().len());
    if start < end {
      self.refs.push(Ref {
        span: start..end,
        target,
        punned: true,
      });
    }
  }

  fn source_file(&mut self, file: SourceFile<'_>) {
    let items: Vec<Item<'_>> = file.items().collect();
    let mut top = Vec::with_capacity(items.len());
    for item in &items {
      let before = self.defs.len();
      match *item {
        Item::Defun(f) => self.def_header(f.0, DefKind::Defun, f.name(), f.docs(), None),
        Item::Defconst(c) => self.def_header(c.0, DefKind::Defconst, c.name(), c.docs(), None),
        _ => {},
      }
      top.push((self.defs.len() > before).then(|| to_u32(before)));
    }
    self.top = std::mem::take(&mut self.own);
    for (item, def) in items.into_iter().zip(top) {
      match item {
        Item::Module(m) => self.module(m),
        Item::Interface(i) => self.interface(i),
        Item::Use(u) => self.use_form(u),
        Item::Defun(f) => self.defun(f, def),
        Item::Defconst(c) => self.defconst(c, def),
        Item::Expr(e) => {
          self.directive(e);
          self.expr(e);
        },
      }
    }
  }

  /// `(namespace 'ns)` and `(load "file")` with literal arguments.
  fn directive(&mut self, e: Expr<'_>) {
    let Expr::App(app) = e else { return };
    let Some(Expr::Var(head)) = app.head() else { return };
    let Some(NameParts::Bare(head)) = head.parts() else {
      return;
    };
    let mut args = app.args();
    let Some(Expr::String(arg)) = args.next() else {
      return;
    };
    let Some(token) = arg.token() else { return };
    let Some(value) = token.string_value() else { return };
    match head.text() {
      "namespace" => self.namespace = (!value.is_empty()).then_some(value),
      "load" if self.script => self.loads.push((token_span(token), value)),
      _ => {},
    }
  }

  fn def_header(
    &mut self,
    node: SyntaxNode<'_>,
    kind: DefKind,
    name: Option<SyntaxToken<'_>>,
    docs: Option<SyntaxToken<'_>>,
    module: Option<u32>,
  ) {
    let Some(name) = name else { return };
    let i = to_u32(self.defs.len());
    self.own.entry(name.text().to_owned()).or_insert(i);
    let doc_at = node
      .child(K::ParamList)
      .or_else(|| node.child_nodes().find(|n| Expr::cast(*n).is_some()))
      .or_else(|| node.child(K::TypeAnn))
      .map_or(token_span(name).end, |n| span(n).end);
    self.defs.push(Def {
      name: name.text().to_owned(),
      kind,
      module,
      name_span: token_span(name),
      span: span(node),
      params: Vec::new(),
      ty: None,
      docs: doc_text(docs),
      meta: None,
      doc_at,
      requires: Vec::new(),
      acquires: Vec::new(),
      composes: Vec::new(),
      steps: Vec::new(),
      writes: false,
      value: None,
    });
  }

  fn module_items<'a>(&mut self, node: SyntaxNode<'a>, items: impl Iterator<Item = ModuleItem<'a>>, interface: bool) {
    let name = node.token(K::Ident);
    let Some(name) = name else {
      return;
    };
    let index = to_u32(self.modules.len());
    let docs = node.child_nodes().find_map(|n| match n.kind() {
      K::DocAnnotation | K::DocString => n.token(K::String),
      _ => None,
    });
    let governance = node.child(K::Governance).and_then(|g| g.tokens().next());
    if let Some(g) = governance.filter(|g| g.kind() == K::String)
      && let Some(name) = g.string_value()
    {
      self.keysets.push(KeysetRef {
        span: token_span(g),
        name,
        define: false,
      });
    }
    let items_at = items_at(node);
    self.modules.push(ModuleDecl {
      name: ModName {
        namespace: self.namespace.clone(),
        name: name.text().to_owned(),
      },
      interface,
      name_span: token_span(name),
      span: span(node),
      docs: doc_text(docs),
      governance: governance.map(|g| g.text().to_owned()),
      defs: 0..0,
      implements: Vec::new(),
      items_at,
      has_models: subtree_has_model(node, model_annotation_has_verification_items),
    });
    self.module = Some(index);
    self.own.clear();
    let items: Vec<ModuleItem<'a>> = items.collect();
    let first = to_u32(self.defs.len());
    let mut header = Vec::with_capacity(items.len());
    for item in &items {
      let before = self.defs.len();
      let m = Some(index);
      match *item {
        ModuleItem::Defun(f) => self.def_header(f.0, DefKind::Defun, f.name(), f.docs(), m),
        ModuleItem::Defcap(c) => self.def_header(c.0, DefKind::Defcap, c.name(), c.docs(), m),
        ModuleItem::Defconst(c) => self.def_header(c.0, DefKind::Defconst, c.name(), c.docs(), m),
        ModuleItem::Defschema(s) => self.def_header(s.0, DefKind::Defschema, s.name(), s.docs(), m),
        ModuleItem::Deftable(t) => self.def_header(t.0, DefKind::Deftable, t.name(), t.docs(), m),
        ModuleItem::Defpact(p) => self.def_header(p.0, DefKind::Defpact, p.name(), p.docs(), m),
        ModuleItem::Defcircuit(c) => self.def_header(c.0, DefKind::Defcircuit, c.name(), c.docs(), m),
        ModuleItem::Defledger(l) => self.def_header(l.0, DefKind::Defledger, l.name(), l.docs(), m),
        ModuleItem::Definit(i) => self.definit_header(i, m),
        ModuleItem::Defenum(e) => self.def_header(e.0, DefKind::Defenum, e.name(), e.docs(), m),
        ModuleItem::Use(_) | ModuleItem::Implements(_) | ModuleItem::Bless(_) => {},
      }
      header.push((self.defs.len() > before).then(|| to_u32(before)));
    }
    self.modules[index as usize].defs = first..to_u32(self.defs.len());
    if let Some(g) = governance.filter(|g| g.kind() == K::Ident) {
      self.bare_name(g);
    }
    for (item, def) in items.into_iter().zip(header) {
      match item {
        ModuleItem::Use(u) => self.use_form(u),
        ModuleItem::Implements(i) => {
          if let Some(r) = i.interface() {
            self.module_ref(r);
            if let Some(name) = mod_name(r) {
              self.modules[index as usize].implements.push((name, span(r.0)));
            }
          }
        },
        ModuleItem::Bless(_) => {},
        ModuleItem::Defun(f) => self.defun(f, def),
        ModuleItem::Defcap(c) => self.defcap(c, def),
        ModuleItem::Defconst(c) => self.defconst(c, def),
        ModuleItem::Defschema(s) => self.defschema(s, def),
        ModuleItem::Deftable(t) => self.deftable(t, def),
        ModuleItem::Defpact(p) => self.defpact(p, def),
        ModuleItem::Defcircuit(c) => self.defcircuit(c, def),
        ModuleItem::Defledger(l) => self.defledger(l, def),
        ModuleItem::Definit(i) => self.definit(i, def),
        ModuleItem::Defenum(e) => self.defenum(e, def),
      }
      self.current = None;
    }
    self.model_annotations(node);
    self.module = None;
    self.own.clear();
  }

  fn module(&mut self, m: Module<'_>) {
    self.module_items(m.0, m.items(), false);
  }

  fn interface(&mut self, i: Interface<'_>) {
    self.module_items(i.0, i.items(), true);
  }

  fn use_form(&mut self, u: Use<'_>) {
    let Some(r) = u.module() else { return };
    let Some(module) = mod_name(r) else { return };
    self.module_ref(r);
    let imports = u.imports().map(|names| {
      names
        .map(|t| {
          self.reference(t, Target::Member(module.clone()));
          Typed {
            name: t.text().to_owned(),
            ty: None,
            span: token_span(t),
          }
        })
        .collect()
    });
    self.uses.push(UseDecl {
      module,
      imports,
      owner: self.module,
      at: span(u.0).start,
      span: span(u.0),
      hashed: u.hash().is_some(),
      list: u.0.child(K::ImportList).map(span),
    });
  }

  fn module_ref(&mut self, r: ModuleRef<'_>) {
    let Some(module) = mod_name(r) else { return };
    let (ns, name) = r.parts();
    if let Some(ns) = ns {
      self.reference(ns, Target::Namespace);
    }
    if let Some(name) = name {
      self.reference(name, Target::Module(module));
    }
  }

  fn definit_header(&mut self, init: Definit<'_>, module: Option<u32>) {
    let Some(kw) = init.0.token(K::Ident) else { return };
    let i = to_u32(self.defs.len());
    self.own.entry("init".to_owned()).or_insert(i);
    let doc_at = init
      .0
      .child(K::ParamList)
      .or_else(|| init.0.child(K::TypeAnn))
      .map_or(token_span(kw).end, |n| span(n).end);
    self.defs.push(Def {
      name: "init".to_owned(),
      kind: DefKind::Definit,
      module,
      name_span: token_span(kw),
      span: span(init.0),
      params: Vec::new(),
      ty: None,
      docs: doc_text(init.docs()),
      meta: None,
      doc_at,
      requires: Vec::new(),
      acquires: Vec::new(),
      composes: Vec::new(),
      steps: Vec::new(),
      writes: false,
      value: None,
    });
  }

  fn ty(&mut self, ty: Option<Type<'_>>) {
    match ty {
      Some(Type::Named(t)) => {
        if self.parse_options.syntax_sugars
          && let Some(&d) = self.own.get(t.text())
          && self.defs[d as usize].kind == DefKind::Defenum
        {
          self.reference(t, Target::Def(d));
        } else {
          self.reference(t, Target::TypeName);
        }
      },
      Some(t @ Type::List(_)) => self.ty(t.element()),
      Some(t @ Type::ModRef(_)) => {
        for r in t.interfaces() {
          self.module_ref(r);
        }
      },
      Some(Type::Schema { head, schema }) => {
        self.reference(head, Target::TypeName);
        self.name(schema);
      },
      Some(Type::App(app)) => {
        if let Some(head) = app.head() {
          self.reference(head, Target::TypeName);
        }
        for arg in app.args() {
          if let kda_pact_syntax::ast::TypeArg::Type(t) = arg {
            self.ty(Some(t));
          }
        }
      },
      None => {},
    }
  }

  fn interfaces(ty: Option<Type<'_>>) -> Vec<ModName> {
    match ty {
      Some(t @ Type::ModRef(_)) => t.interfaces().filter_map(mod_name).collect(),
      _ => Vec::new(),
    }
  }

  /// A name in a type or annotation: a schema, a capability manager.
  fn name(&mut self, n: Name<'_>) {
    match n.parts() {
      Some(NameParts::Bare(t)) => self.bare_name(t),
      Some(parts) => self.qualified(parts),
      None => {},
    }
  }

  fn bare_name(&mut self, t: SyntaxToken<'_>) {
    let target = if let Some(&i) = self.own.get(t.text()) {
      Target::Def(i)
    } else if let Some(&i) = self.top.get(t.text()) {
      Target::Def(i)
    } else {
      Target::Global { owner: self.module }
    };
    self.reference(t, target);
  }

  fn qualified(&mut self, parts: NameParts<'_>) {
    match parts {
      NameParts::Bare(t) => self.bare_name(t),
      NameParts::Qualified {
        namespace,
        module,
        name,
      } => {
        if namespace.is_none() && self.parse_options.syntax_sugars {
          if module.text() == "ledger" && is_ledger_op(name.text()) {
            self.reference(module, Target::Namespace);
            self.reference(name, Target::Native);
            return;
          }
          if let Some(&d) = self.own.get(module.text())
            && self.defs[d as usize].kind == DefKind::Defenum
          {
            self.reference(module, Target::Def(d));
            self.reference(name, Target::Def(d));
            return;
          }
        }
        let m = ModName {
          namespace: namespace.map(|n| n.text().to_owned()),
          name: module.text().to_owned(),
        };
        if let Some(ns) = namespace {
          self.reference(ns, Target::Namespace);
        }
        self.reference(module, Target::Module(m.clone()));
        self.reference(name, Target::Member(m));
      },
      NameParts::Dynamic { reference, name } => match self.local(reference.text()) {
        Some(l) => {
          self.reference(reference, Target::Local(l));
          self.reference(name, Target::Dynamic(l));
        },
        None => self.bare_name(reference),
      },
    }
  }

  fn local(&self, name: &str) -> Option<u32> {
    self
      .scope
      .iter()
      .rev()
      .copied()
      .find(|&l| self.locals[l as usize].name == name)
  }

  fn var(&mut self, parts: NameParts<'_>) {
    match parts {
      NameParts::Bare(t) => {
        if is_native(t.text(), self.script) {
          self.reference(t, Target::Native);
        } else if let Some(l) = self.local(t.text()) {
          self.reference(t, Target::Local(l));
        } else if self.parse_options.syntax_sugars
          && is_sugar_form(t.text())
          && !self.own.contains_key(t.text())
          && !self.top.contains_key(t.text())
        {
          self.reference(t, Target::Native);
        } else {
          self.bare_name(t);
        }
      },
      parts => self.qualified(parts),
    }
  }

  /// Declares a local visible over `scope` and brings it into scope.
  fn bind(&mut self, p: Param<'_>, kind: LocalKind, scope: Span, def: Option<u32>) -> Option<Typed> {
    self.bind_in(p, kind, scope, def, None, None)
  }

  fn bind_in(
    &mut self,
    p: Param<'_>,
    kind: LocalKind,
    scope: Span,
    def: Option<u32>,
    binder: Option<Span>,
    value: Option<Span>,
  ) -> Option<Typed> {
    let name = p.name()?;
    self.ty(p.ty());
    let typed = Typed {
      name: name.text().to_owned(),
      ty: type_text(p.ty()),
      span: token_span(name),
    };
    let i = to_u32(self.locals.len());
    let shadowed = match self.local(&typed.name) {
      Some(l) => Some(Shadowed::Local(l)),
      None => self
        .own
        .get(&typed.name)
        .or_else(|| self.top.get(&typed.name))
        .map(|&d| Shadowed::Def(d)),
    };
    if let Some(shadowed) = shadowed {
      self.shadows.push((i, shadowed));
    }
    self.locals.push(Local {
      name: typed.name.clone(),
      kind,
      span: typed.span.clone(),
      scope,
      ty: typed.ty.clone(),
      interfaces: Self::interfaces(p.ty()),
      def,
      binder,
      value,
    });
    self.scope.push(i);
    Some(typed)
  }

  fn params<'a>(&mut self, params: impl Iterator<Item = Param<'a>>, node: SyntaxNode<'a>, def: Option<u32>) {
    let scope = span(node);
    let typed: Vec<Typed> = params
      .filter_map(|p| self.bind(p, LocalKind::Param, scope.clone(), def))
      .collect();
    if let Some(d) = def {
      self.defs[d as usize].params = typed;
    }
  }

  fn set_type(&mut self, def: Option<u32>, ty: Option<Type<'_>>) {
    self.ty(ty);
    if let Some(d) = def {
      self.defs[d as usize].ty = type_text(ty);
    }
  }

  fn defun(&mut self, f: Defun<'_>, def: Option<u32>) {
    self.current = def;
    let depth = self.scope.len();
    self.set_type(def, f.return_type());
    self.params(f.params(), f.0, def);
    self.model_annotations(f.0);
    for e in f.body() {
      self.expr(e);
    }
    self.scope.truncate(depth);
  }

  fn defcap(&mut self, c: Defcap<'_>, def: Option<u32>) {
    self.current = def;
    let depth = self.scope.len();
    self.set_type(def, c.return_type());
    self.params(c.params(), c.0, def);
    self.model_annotations(c.0);
    let meta = c.0.child_nodes().find(|n| matches!(n.kind(), K::Managed | K::Event));
    if let Some(meta) = meta {
      if let Some(d) = def {
        self.defs[d as usize].meta = Some(meta.text().to_owned());
      }
      if let Some(p) = meta.token(K::Ident)
        && let Some(l) = self.local(p.text())
      {
        self.reference(p, Target::Local(l));
      }
      if let Some(manager) = meta.child(K::Name) {
        self.name(Name(manager));
      }
    }
    for e in c.body() {
      self.expr(e);
    }
    self.scope.truncate(depth);
  }

  fn defpact(&mut self, p: Defpact<'_>, def: Option<u32>) {
    self.current = def;
    let depth = self.scope.len();
    self.set_type(def, p.return_type());
    self.params(p.params(), p.0, def);
    self.model_annotations(p.0);
    for step in p.steps() {
      let (step_span, rollback, exprs): (Span, bool, Vec<Expr<'_>>) = match step {
        PactStep::Step(s) => (span(s.0), false, s.exprs().collect()),
        PactStep::WithRollback(s) => (span(s.0), true, s.exprs().collect()),
      };
      if let Some(d) = def {
        self.defs[d as usize].steps.push((step_span, rollback));
      }
      for e in exprs {
        self.expr(e);
      }
    }
    self.scope.truncate(depth);
  }

  fn defconst(&mut self, c: Defconst<'_>, def: Option<u32>) {
    self.set_type(def, c.ty());
    if let Some(v) = c.value() {
      if let Some(d) = def {
        self.defs[d as usize].value = Some(span(v.syntax()));
      }
      self.expr(v);
    }
  }

  fn defschema(&mut self, s: Defschema<'_>, def: Option<u32>) {
    let mut fields = Vec::new();
    for f in s.fields() {
      self.ty(f.ty());
      if let Some(name) = f.name() {
        fields.push(Typed {
          name: name.text().to_owned(),
          ty: type_text(f.ty()),
          span: token_span(name),
        });
      }
    }
    if let Some(d) = def {
      self.defs[d as usize].params = fields;
    }
    self.model_annotations(s.0);
  }

  /// Resolves references to parameters, tables, schemas, and definitions inside
  /// `@model [...]` annotations so navigation, highlight, and rename keep
  /// formal verification properties in sync.
  fn model_annotations(&mut self, node: SyntaxNode<'_>) {
    for ann in node.child_nodes().filter(|n| n.kind() == K::ModelAnnotation) {
      self.walk_model_tokens(ann);
    }
  }

  fn walk_model_tokens(&mut self, node: SyntaxNode<'_>) {
    for tok in node.tokens() {
      if tok.kind() != K::Ident {
        continue;
      }
      let name = tok.text();
      if is_model_keyword(name) {
        continue;
      }
      if let Some(l) = self.local(name) {
        self.reference(tok, Target::Local(l));
      } else if let Some(&d) = self.own.get(name).or_else(|| self.top.get(name)) {
        self.reference(tok, Target::Def(d));
      }
    }
    for child in node.child_nodes() {
      self.walk_model_tokens(child);
    }
  }

  fn deftable(&mut self, t: Deftable<'_>, def: Option<u32>) {
    if let Some(schema) = t.schema() {
      self.name(schema);
      if let Some(d) = def {
        self.defs[d as usize].ty = Some(schema.0.text().to_owned());
      }
    }
  }

  fn defcircuit(&mut self, c: Defcircuit<'_>, def: Option<u32>) {
    self.current = def;
    let depth = self.scope.len();
    self.set_type(def, c.return_type());
    self.params(c.params(), c.0, def);
    self.model_annotations(c.0);
    for e in c.body() {
      self.expr(e);
    }
    self.scope.truncate(depth);
  }

  fn definit(&mut self, init: Definit<'_>, def: Option<u32>) {
    self.current = def;
    let depth = self.scope.len();
    self.set_type(def, init.return_type());
    self.params(init.params(), init.0, def);
    self.model_annotations(init.0);
    for e in init.body() {
      self.expr(e);
    }
    self.scope.truncate(depth);
  }

  fn defledger(&mut self, l: Defledger<'_>, def: Option<u32>) {
    self.set_type(def, l.ty());
    self.model_annotations(l.0);
  }

  fn defenum(&mut self, e: Defenum<'_>, def: Option<u32>) {
    let variants: Vec<Typed> = e
      .variants()
      .map(|v| Typed {
        name: v.text().to_owned(),
        ty: None,
        span: token_span(v),
      })
      .collect();
    if let Some(d) = def {
      self.defs[d as usize].params = variants;
    }
    self.model_annotations(e.0);
  }

  fn bind_pattern_token(&mut self, tok: SyntaxToken<'_>, scope: Span) {
    let name = tok.text().to_owned();
    let tok_span = token_span(tok);
    let i = to_u32(self.locals.len());
    let shadowed = match self.local(&name) {
      Some(l) => Some(Shadowed::Local(l)),
      None => self
        .own
        .get(&name)
        .or_else(|| self.top.get(&name))
        .map(|&d| Shadowed::Def(d)),
    };
    if let Some(shadowed) = shadowed {
      self.shadows.push((i, shadowed));
    }
    self.locals.push(Local {
      name,
      kind: LocalKind::Bind,
      span: tok_span,
      scope,
      ty: None,
      interfaces: Vec::new(),
      def: None,
      binder: None,
      value: None,
    });
    self.scope.push(i);
  }

  fn exprs<'a>(&mut self, es: impl Iterator<Item = Expr<'a>>) {
    for e in es {
      self.expr(e);
    }
  }

  fn expr(&mut self, e: Expr<'_>) {
    match e {
      Expr::Var(v) => {
        if let Some(parts) = v.parts() {
          self.var(parts);
        }
      },
      Expr::List(l) => self.exprs(l.items()),
      Expr::Object(o) => {
        for entry in o.entries() {
          match entry {
            ObjectEntry::Field(f) => {
              if let Some(v) = f.value() {
                self.expr(v);
              }
            },
            ObjectEntry::Punned(p) => {
              if let Some(key) = p.key()
                && let Some(ident) = key.text().strip_prefix('\'')
                && !ident.is_empty()
              {
                let target = if let Some(l) = self.local(ident) {
                  Target::Local(l)
                } else if let Some(&d) = self.own.get(ident).or_else(|| self.top.get(ident)) {
                  Target::Def(d)
                } else {
                  Target::Global { owner: self.module }
                };
                self.punned_reference(key, target);
              }
            },
          }
        }
      },
      Expr::App(a) => self.app(a),
      Expr::Let(l) => self.let_expr(l),
      Expr::Lambda(l) => self.lambda(l),
      Expr::Binding(b) => self.binding(b, span(b.0).end..span(b.0).end),
      Expr::Match(m) => {
        if let Some(s) = m.scrutinee() {
          self.expr(s);
        }
        for arm in m.arms() {
          let depth = self.scope.len();
          let arm_scope = span(arm.0);
          match arm.pattern() {
            Some(Expr::App(app)) => {
              if let Some(Expr::Var(head)) = app.head()
                && let Some(NameParts::Bare(h)) = head.parts()
                && matches!(h.text(), "some" | "left" | "right")
              {
                self.reference(h, Target::Native);
                if let Some(Expr::Var(v)) = app.args().next()
                  && let Some(NameParts::Bare(tok)) = v.parts()
                  && tok.text() != "_"
                {
                  self.bind_pattern_token(tok, arm_scope);
                }
              }
            },
            Some(Expr::Var(v)) => match v.parts() {
              Some(NameParts::Bare(tok)) if tok.text() == "none" => {
                self.reference(tok, Target::Native);
              },
              Some(NameParts::Bare(tok)) if tok.text() == "_" => {},
              Some(parts) => self.qualified(parts),
              None => {},
            },
            _ => {},
          }
          self.exprs(arm.body());
          self.scope.truncate(depth);
        }
      },
      Expr::Integer(_) | Expr::Decimal(_) | Expr::String(_) | Expr::Bool(_) | Expr::Unit(_) => {},
    }
  }

  /// A binding scopes over the arguments after it.
  fn app(&mut self, a: App<'_>) {
    self.special_app(a);
    let depth = self.scope.len();
    let end = span(a.0).end;
    for e in a.0.exprs() {
      match e {
        Expr::Binding(b) => self.binding(b, span(b.0).end..end),
        e => self.expr(e),
      }
    }
    self.scope.truncate(depth);
  }

  fn binding(&mut self, b: Binding<'_>, scope: Span) {
    for pair in b.pairs() {
      if let Some(p) = pair.param() {
        self.bind_in(p, LocalKind::Bind, scope.clone(), None, Some(span(pair.0)), None);
      }
    }
  }

  /// What the natives that name capabilities and keysets record:
  /// `with-capability`'s scope, `require-capability`'s requirement, and
  /// keyset names in string literals.
  fn special_app(&mut self, a: App<'_>) {
    let Some(Expr::Var(head)) = a.head() else { return };
    let Some(NameParts::Bare(head)) = head.parts() else {
      return;
    };
    let first = a.args().next();
    let cap_name = || match first {
      Some(Expr::App(cap)) => match cap.head() {
        Some(Expr::Var(v)) => v
          .0
          .tokens()
          .filter(|t| t.kind() == K::Ident)
          .last()
          .map(|t| t.text().to_owned()),
        _ => None,
      },
      _ => None,
    };
    match head.text() {
      "with-capability" => {
        if let Some(name) = cap_name() {
          if let Some(d) = self.current
            && !self.defs[d as usize].acquires.contains(&name)
          {
            self.defs[d as usize].acquires.push(name.clone());
          }
          self.acquired.push((span(a.0), name));
        }
      },
      "require-capability" => {
        if let (Some(name), Some(d)) = (cap_name(), self.current)
          && !self.defs[d as usize].requires.contains(&name)
        {
          self.defs[d as usize].requires.push(name);
        }
      },
      "compose-capability" => {
        if let (Some(name), Some(d)) = (cap_name(), self.current)
          && !self.defs[d as usize].composes.contains(&name)
        {
          self.defs[d as usize].composes.push(name);
        }
      },
      "insert" | "update" | "write" => {
        if let Some(d) = self.current {
          self.defs[d as usize].writes = true;
        }
      },
      native @ ("define-keyset" | "keyset-ref-guard" | "enforce-keyset" | "describe-keyset") => {
        if let Some(Expr::String(s)) = first
          && let Some(token) = s.token()
          && let Some(name) = token.string_value()
        {
          self.keysets.push(KeysetRef {
            span: token_span(token),
            name,
            define: native == "define-keyset",
          });
        }
      },
      _ => {},
    }
  }

  /// `let` and `let*` alike bind sequentially.
  fn let_expr(&mut self, l: LetExpr<'_>) {
    let depth = self.scope.len();
    let end = span(l.0).end;
    for b in l.binders() {
      if let Some(v) = b.value() {
        self.expr(v);
      }
      if let Some(p) = b.param() {
        let value = b.value().map(|v| span(v.syntax()));
        self.bind_in(p, LocalKind::Let, span(b.0).end..end, None, Some(span(b.0)), value);
      }
    }
    self.exprs(l.body());
    self.scope.truncate(depth);
  }

  fn lambda(&mut self, l: LambdaExpr<'_>) {
    let depth = self.scope.len();
    let scope = span(l.0);
    for p in l.params() {
      self.bind(p, LocalKind::Lambda, scope.clone(), None);
    }
    self.exprs(l.body());
    self.scope.truncate(depth);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn interface_hash_tracks_model_annotations() {
    let base = "(module m g
  @model [(private-table a)]
  (defcap g () true)
  (defschema s v:integer)
  (deftable a:{s})
  (deftable b:{s})
  (defun f:integer (x:integer)
    @model [(witness x)]
    (+ x 1)))";
    let same_ws = "(module m g
  @model [(private-table a)]
  (defcap g () true)
  (defschema s v:integer)
  (deftable a:{s})
  (deftable b:{s})
  (defun f:integer (x:integer)
    @model [(witness x)]
    ;; comment and different typed body
    (+ x 2)))";
    let changed_table = base.replace("(private-table a)", "(private-table b)");
    let changed_witness = base.replace("(witness x)", "(public x)");

    let m_base = FileModel::new(Arc::from(base), false, None);
    let m_ws = FileModel::new(Arc::from(same_ws), false, None);
    let m_table = FileModel::new(Arc::from(changed_table), false, None);
    let m_witness = FileModel::new(Arc::from(changed_witness), false, None);

    assert_eq!(m_base.interface_hash, m_ws.interface_hash);
    assert_ne!(m_base.interface_hash, m_table.interface_hash);
    assert_ne!(m_base.interface_hash, m_witness.interface_hash);
  }

  #[test]
  fn has_models_filters_target_only_directives() {
    let target_only = "(module m g
  @model [(target 'midnight), (private-table notes)]
  (defcap g () true)
  (defschema s v:integer)
  (deftable notes:{s})
  (defun f:integer (secret:integer)
    @model [(witness secret)]
    secret))";
    let mixed = "(module m g
  @model [(target 'midnight) (property (>= result 0))]
  (defcap g () true)
  (defun f:integer (x:integer) x))";

    let m_target = FileModel::new(Arc::from(target_only), false, None);
    assert!(m_target.has_target_directives);
    assert!(!m_target.modules[0].has_models);

    let m_mixed = FileModel::new(Arc::from(mixed), false, None);
    assert!(m_mixed.has_target_directives);
    assert!(m_mixed.modules[0].has_models);
  }
}

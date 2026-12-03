//! Lays a syntax tree out as a document.
//!
//! Every node is turned into a list of elements, one per significant token
//! or child node, in source order. Comments ride on the element they belong
//! to: a comment on the same line as an element trails it, any other comment
//! leads the next element. Each node kind then arranges its elements, so
//! every token is printed exactly once and in order by construction.

use kda_pact_syntax::{Child, NodeId, Parse, SyntaxKind as K};

use crate::doc::{Doc, align, concat, group, nest};

pub(crate) struct Layout<'a> {
  pub(crate) src: &'a str,
  pub(crate) parse: &'a Parse,
}

struct Comment<'a> {
  text: &'a str,
  blank_before: bool,
}

struct Elem<'a> {
  kind: K,
  /// The source text of an element that is one token, for matching
  /// keywords and application heads.
  token: Option<&'a str>,
  doc: Doc<'a>,
  leading: Vec<Comment<'a>>,
  trailing: Option<&'a str>,
  /// An empty line separated this element from what came before.
  blank_before: bool,
  /// Whitespace or a comment separated this element from the one before.
  space_before: bool,
}

impl<'a> Elem<'a> {
  /// Whether an empty line precedes the element together with its leading
  /// comments.
  fn blank_above(&self) -> bool {
    self.leading.first().map_or(self.blank_before, |c| c.blank_before)
  }

  fn render(self) -> Doc<'a> {
    if self.leading.is_empty() && self.trailing.is_none() {
      return self.doc;
    }
    let mut out = Vec::with_capacity(self.leading.len() * 2 + 3);
    let has_leading = !self.leading.is_empty();
    for (i, c) in self.leading.into_iter().enumerate() {
      if i > 0 && c.blank_before {
        out.push(Doc::Blank);
      }
      out.push(Doc::Comment {
        text: c.text,
        own_line: true,
      });
    }
    if has_leading && self.blank_before {
      out.push(Doc::Blank);
    }
    out.push(self.doc);
    if let Some(text) = self.trailing {
      out.push(Doc::Comment { text, own_line: false });
    }
    concat(out)
  }

  /// Appends `next` to this element, `sep` between them, keeping both
  /// elements' comments in place.
  fn absorb(&mut self, mut next: Elem<'a>, sep: Doc<'a>) {
    let mut parts = Vec::with_capacity(4);
    parts.push(std::mem::replace(&mut self.doc, Doc::Nil));
    if let Some(text) = self.trailing.take() {
      parts.push(Doc::Comment { text, own_line: false });
    }
    parts.push(sep);
    self.trailing = next.trailing.take();
    parts.push(next.render());
    self.doc = concat(parts);
    self.token = None;
  }
}

/// A node's elements and the comments after its last one, which only the
/// root can have.
struct Elems<'a> {
  items: Vec<Elem<'a>>,
  dangling: Vec<Comment<'a>>,
}

/// Elements of a parenthesised or bracketed form, split around the opening
/// and closing tokens.
struct Bracketed<'a> {
  open: Elem<'a>,
  inner: Vec<Elem<'a>>,
  close: Option<Elem<'a>>,
}

impl<'a> Bracketed<'a> {
  fn new(mut items: Vec<Elem<'a>>) -> Self {
    let close = (items.len() > 1).then(|| items.pop()).flatten();
    let mut it = items.into_iter();
    let open = it.next().unwrap_or_else(|| empty_elem(K::Error));
    Self {
      open,
      inner: it.collect(),
      close,
    }
  }

  /// The closing token's own-line comments, which sit inside the form, and
  /// the token itself.
  fn split_close(close: Option<Elem<'a>>) -> (Doc<'a>, Doc<'a>) {
    let Some(mut close) = close else {
      return (Doc::Nil, Doc::Nil);
    };
    let comments = std::mem::take(&mut close.leading)
      .into_iter()
      .enumerate()
      .flat_map(|(i, c)| {
        let blank = (i > 0 && c.blank_before).then_some(Doc::Blank);
        blank.into_iter().chain([Doc::Comment {
          text: c.text,
          own_line: true,
        }])
      })
      .collect();
    (concat(comments), close.render())
  }
}

fn empty_elem<'a>(kind: K) -> Elem<'a> {
  Elem {
    kind,
    token: None,
    doc: Doc::Nil,
    leading: Vec::new(),
    trailing: None,
    blank_before: false,
    space_before: false,
  }
}

/// How the elements after a form's head are placed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Body {
  /// Each on its own line, indented.
  Lines,
  /// On the head's line if the whole form fits, otherwise as [`Body::Lines`].
  Group,
}

/// Separates `next` from what precedes it on a new line, keeping one empty
/// line where the source had any.
fn line_before(next: &Elem<'_>, line: Doc<'static>) -> Doc<'static> {
  if next.blank_above() {
    concat(vec![line, Doc::Blank])
  } else {
    line
  }
}

/// Merges each element for which `tight` holds into the one before it.
fn glue<'a>(items: Vec<Elem<'a>>, tight: impl Fn(&Elem<'a>) -> bool) -> Vec<Elem<'a>> {
  let mut out: Vec<Elem<'a>> = Vec::with_capacity(items.len());
  for e in items {
    match out.last_mut() {
      Some(prev) if tight(&e) => prev.absorb(e, Doc::Nil),
      _ => out.push(e),
    }
  }
  out
}

fn commas(items: Vec<Elem<'_>>) -> Vec<Elem<'_>> {
  glue(items, |next| next.kind == K::Comma)
}

fn is_atom(kind: K) -> bool {
  matches!(
    kind,
    K::Var | K::Integer | K::Decimal | K::StringLit | K::Bool | K::Unit | K::Ident | K::PropAtom
  )
}

/// Leading arguments an application keeps on its head's line when it breaks,
/// and whether the rest are statements, which always go on their own lines
/// when there is more than one.
fn app_shape(head: &str) -> (usize, bool) {
  match head {
    "with-capability" | "bind" | "resume" | "when" | "unless" | "->" | "->>" => (1, true),
    "with-read" | "with-default-read" => (2, true),
    "do" => (0, true),
    "if" | "enforce" | "enforce-one" | "format" | "expect" | "expect-failure" | "expect-that" => (1, false),
    "update" | "insert" | "write" => (2, false),
    _ => (0, false),
  }
}

impl<'a> Layout<'a> {
  pub(crate) fn source_file(&self) -> Doc<'a> {
    let Elems { items, dangling } = self.elems(kda_pact_syntax::Tree::ROOT);
    let mut out = Vec::with_capacity(items.len() * 2 + dangling.len() * 2);
    for (i, e) in items.into_iter().enumerate() {
      if i > 0 {
        out.push(line_before(&e, Doc::Hard));
      }
      out.push(e.render());
    }
    for c in dangling {
      if c.blank_before {
        out.push(Doc::Blank);
      }
      out.push(Doc::Comment {
        text: c.text,
        own_line: true,
      });
    }
    concat(out)
  }

  fn elems(&self, id: NodeId) -> Elems<'a> {
    let tokens = &self.parse.tokens;
    let mut items: Vec<Elem<'a>> = Vec::new();
    let mut leading = Vec::new();
    let mut newlines = 0usize;
    let mut space = false;
    for child in self.parse.tree.children(id) {
      let (kind, token, doc) = match child {
        Child::Token(t) => {
          let kind = tokens.kinds[t as usize];
          let text = tokens.text(self.src, t as usize);
          match kind {
            K::Whitespace => {
              newlines += text.bytes().filter(|&b| b == b'\n').count();
              space = true;
              continue;
            },
            K::Comment => {
              let text = text.trim_end();
              match items.last_mut() {
                Some(prev) if newlines == 0 && leading.is_empty() => prev.trailing = Some(text),
                _ => leading.push(Comment {
                  text,
                  blank_before: newlines >= 2,
                }),
              }
              // The comment token ends its line.
              newlines = 1;
              space = true;
              continue;
            },
            _ => (kind, Some(text), Doc::Text(text)),
          }
        },
        Child::Node(n) => {
          let range = self.parse.tree.token_range(n);
          let text = (range.len() == 1).then(|| tokens.text(self.src, range.start as usize));
          (self.parse.tree.kind(n), text, self.node(n))
        },
      };
      items.push(Elem {
        kind,
        token,
        doc,
        leading: std::mem::take(&mut leading),
        trailing: None,
        blank_before: newlines >= 2,
        space_before: space,
      });
      newlines = 0;
      space = false;
    }
    Elems {
      items,
      dangling: leading,
    }
  }

  fn node(&self, id: NodeId) -> Doc<'a> {
    kda_pact_syntax::stack::grow(|| self.node_inner(id))
  }

  fn node_inner(&self, id: NodeId) -> Doc<'a> {
    let kind = self.parse.tree.kind(id);
    let items = self.elems(id).items;
    match kind {
      K::Module => form(Bracketed::new(items), 3, Body::Lines),
      K::Defun | K::Defcap | K::Defpact | K::Defcircuit | K::Definit => {
        let b = glued_form(items, |next| next.kind == K::TypeAnn);
        let head = b
          .inner
          .iter()
          .position(|e| e.kind == K::ParamList)
          .map_or(b.inner.len(), |i| i + 1);
        form(b, head, Body::Lines)
      },
      K::Defledger => form(glued_form(items, |next| next.kind == K::TypeAnn), 2, Body::Lines),
      K::Defenum => defenum_form(items),
      K::MatchArm => {
        let b = Bracketed::new(items);
        let body = if b.inner.len() > 2 { Body::Lines } else { Body::Group };
        form(b, 1, body)
      },
      K::Defconst => form(glued_form(items, |next| next.kind == K::TypeAnn), 3, Body::Lines),
      K::Interface | K::Defschema | K::MatchExpr => form(Bracketed::new(items), 2, Body::Lines),
      K::Deftable => {
        let b = glued_form(items, |next| {
          matches!(next.kind, K::TypeAnn | K::Colon | K::LBrace | K::Name | K::RBrace)
        });
        form(b, 2, Body::Lines)
      },
      K::Step | K::StepWithRollback => {
        let b = Bracketed::new(items);
        let exprs = b
          .inner
          .iter()
          .filter(|e| e.kind != K::ModelAnnotation)
          .count()
          .saturating_sub(1);
        let entity = usize::from(exprs == if kind == K::Step { 2 } else { 3 });
        form(b, 1 + entity, Body::Lines)
      },
      K::Use | K::Implements | K::Bless => {
        let b = Bracketed::new(items);
        let n = b.inner.len();
        form(b, n, Body::Group)
      },
      K::LetExpr | K::LambdaExpr => {
        let b = Bracketed::new(items);
        let body = if b.inner.len() > 3 { Body::Lines } else { Body::Group };
        form(b, 2, body)
      },
      K::Binder | K::TypeApp | K::WitnessParamGroup => form(Bracketed::new(items), 1, Body::Group),
      K::App => app(Bracketed::new(items)),
      K::ParamList | K::BinderList => bracketed(Bracketed::new(items), false, false),
      K::ImportList => bracketed(Bracketed::new(items), false, true),
      K::List => {
        let mut b = Bracketed::new(items);
        b.inner = commas(b.inner);
        let fill = b.inner.iter().all(|e| is_atom(e.kind));
        bracketed(b, false, fill)
      },
      K::Object | K::Binding => {
        let mut b = Bracketed::new(items);
        b.inner = commas(b.inner);
        bracketed(b, true, false)
      },
      K::Field => joined(glue(items, |next| next.kind == K::Colon)),
      K::BindPair | K::DocAnnotation | K::Managed => joined(items),
      K::ModelAnnotation => {
        let mut it = items.into_iter();
        let Some(mut kw) = it.next() else { return Doc::Nil };
        let mut b = Bracketed::new(it.collect());
        b.inner = props(b.inner);
        let list = bracketed(b, false, false);
        let list = Elem {
          doc: list,
          ..empty_elem(K::PropList)
        };
        kw.absorb(list, Doc::Space);
        kw.render()
      },
      K::PropSeq => {
        let mut b = Bracketed::new(items);
        b.inner = props(b.inner);
        let head = match b.inner.first().and_then(|e| e.token) {
          Some("defproperty") => b.inner.len().saturating_sub(1),
          _ => 1,
        };
        form(b, head, Body::Group)
      },
      K::PropList => {
        let mut b = Bracketed::new(items);
        b.inner = props(b.inner);
        bracketed(b, false, false)
      },
      _ => tight(items),
    }
  }
}

fn defenum_form(items: Vec<Elem<'_>>) -> Doc<'_> {
  let b = Bracketed::new(items);
  let has_ann = b
    .inner
    .iter()
    .any(|e| matches!(e.kind, K::DocAnnotation | K::DocString | K::ModelAnnotation));
  form(b, 2, if has_ann { Body::Lines } else { Body::Group })
}

fn app(b: Bracketed<'_>) -> Doc<'_> {
  let head = b.inner.first().filter(|e| e.kind == K::Var).and_then(|e| e.token);
  let (keep, statements) = head.map_or((0, false), app_shape);
  let head_n = (1 + keep).min(b.inner.len());
  let body_len = b.inner[head_n..].iter().filter(|e| e.kind != K::Binding).count();
  let body = if statements && body_len > 1 {
    Body::Lines
  } else {
    Body::Group
  };
  form(b, head_n, body)
}

fn glued_form<'a>(items: Vec<Elem<'a>>, tight: impl Fn(&Elem<'a>) -> bool) -> Bracketed<'a> {
  let mut b = Bracketed::new(items);
  b.inner = glue(b.inner, tight);
  b
}

/// Property syntax is a soup of atoms, so tokens the author wrote without
/// space between them (`account:string`, `a,`) stay together.
fn props(items: Vec<Elem<'_>>) -> Vec<Elem<'_>> {
  glue(items, |next| !next.space_before)
}

/// `(head ... body ...)`: the first `head_n` inner elements on the opening
/// line, the rest placed by `body`, indented one step.
fn form(b: Bracketed<'_>, head_n: usize, body: Body) -> Doc<'_> {
  let Bracketed { open, inner, close } = b;
  let (close_comments, close) = Bracketed::split_close(close);
  let mut parts = Vec::with_capacity(inner.len() * 2 + 1);
  for (i, e) in inner.into_iter().enumerate() {
    if i >= head_n {
      let line = match body {
        Body::Lines => Doc::Hard,
        Body::Group => Doc::Line,
      };
      if i == head_n {
        parts.push(line);
      } else {
        parts.push(line_before(&e, line));
      }
    } else if i > 0 {
      parts.push(Doc::Space);
    }
    parts.push(e.render());
  }
  parts.push(close_comments);
  let doc = concat(vec![open.render(), nest(concat(parts)), close]);
  match body {
    Body::Lines => doc,
    Body::Group => group(doc),
  }
}

/// `[a b c]`, `{ 'a: 1, 'b: 2 }`: elements flat, or one per line aligned
/// with the first; `fill` packs as many per line as fit instead.
fn bracketed(b: Bracketed<'_>, pad: bool, fill: bool) -> Doc<'_> {
  let Bracketed { mut open, inner, close } = b;
  let (close_comments, close) = Bracketed::split_close(close);
  if inner.is_empty() {
    return concat(vec![open.render(), close_comments, close]);
  }
  // Inside the alignment, so the elements after it line up with the first.
  let open_comment = open
    .trailing
    .take()
    .map_or(Doc::Nil, |text| Doc::Comment { text, own_line: false });
  let pad_doc = || if pad { Doc::Space } else { Doc::Nil };
  let body = if fill {
    Doc::Fill(inner.into_iter().map(Elem::render).collect())
  } else {
    let mut parts = Vec::with_capacity(inner.len() * 2);
    for (i, e) in inner.into_iter().enumerate() {
      if i > 0 {
        parts.push(Doc::Line);
      }
      parts.push(e.render());
    }
    concat(parts)
  };
  group(concat(vec![
    open.render(),
    pad_doc(),
    align(concat(vec![open_comment, body, close_comments])),
    pad_doc(),
    close,
  ]))
}

/// Elements separated by single spaces.
fn joined(items: Vec<Elem<'_>>) -> Doc<'_> {
  let mut parts = Vec::with_capacity(items.len() * 2);
  for (i, e) in items.into_iter().enumerate() {
    if i > 0 {
      parts.push(Doc::Space);
    }
    parts.push(e.render());
  }
  concat(parts)
}

/// Tokens of one atom (`ns.mod.name`, `1.5`, `x:[integer]`) written
/// together; only a comma is followed by a space (`module{a, b}`).
fn tight(items: Vec<Elem<'_>>) -> Doc<'_> {
  let mut parts = Vec::with_capacity(items.len() * 2);
  let mut after_comma = false;
  for e in items {
    if after_comma {
      parts.push(Doc::Space);
    }
    after_comma = e.kind == K::Comma;
    parts.push(e.render());
  }
  concat(parts)
}

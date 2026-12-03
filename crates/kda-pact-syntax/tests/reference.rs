//! The reference's own lexer and parser suites, ported:
//! `pact-tests/Pact/Core/Test/LexerTests.hs` (token spans) and the lexer,
//! parser and source-slice properties of `LexerParserTests.hs`.
//!
//! The reference's properties render a generated parse tree with its pretty
//! printer and parse it back. Here a generator mirroring the driver's builds
//! the same trees, renders them as that printer lays them out (line breaks
//! only differ in indentation, which the parser ignores), and the tree our
//! parser builds is read back through the typed views into the generator's
//! structure.

use kda_pact_syntax::ast::{self, CapMeta, ModuleItem, NameParts, PactStep, SourceFile};
use kda_pact_syntax::{Entry, LineCol, LineIndex, SyntaxKind as K, lex, parse};

/// Start line and column, end line and column.
type Spanned<'a> = (K, &'a str, (u32, u32, u32, u32));

fn spans(src: &str) -> Vec<Spanned<'_>> {
  let (tokens, errors) = lex(src);
  assert_eq!(errors, [], "{src:?}");
  let index = LineIndex::new(src);
  (0..tokens.len())
    .filter(|&i| !tokens.kinds[i].is_trivia())
    .map(|i| {
      let LineCol { line: sl, col: sc } = index.line_col(src, tokens.starts[i]);
      let LineCol { line: el, col: ec } = index.line_col(src, tokens.starts[i + 1]);
      (tokens.kinds[i], tokens.text(src, i), (sl, sc, el, ec))
    })
    .collect()
}

#[test]
fn lexer_spans_single_line() {
  assert_eq!(
    spans("(test :X (x: integer) true)"),
    [
      (K::LParen, "(", (0, 0, 0, 1)),
      (K::Ident, "test", (0, 1, 0, 5)),
      (K::Colon, ":", (0, 6, 0, 7)),
      (K::Ident, "X", (0, 7, 0, 8)),
      (K::LParen, "(", (0, 9, 0, 10)),
      (K::Ident, "x", (0, 10, 0, 11)),
      (K::Colon, ":", (0, 11, 0, 12)),
      (K::Ident, "integer", (0, 13, 0, 20)),
      (K::RParen, ")", (0, 20, 0, 21)),
      (K::True, "true", (0, 22, 0, 26)),
      (K::RParen, ")", (0, 26, 0, 27)),
    ]
  );
}

#[test]
fn lexer_spans_single_line_with_spaces() {
  assert_eq!(
    spans("(test   :X   (x:   integer) true  )"),
    [
      (K::LParen, "(", (0, 0, 0, 1)),
      (K::Ident, "test", (0, 1, 0, 5)),
      (K::Colon, ":", (0, 8, 0, 9)),
      (K::Ident, "X", (0, 9, 0, 10)),
      (K::LParen, "(", (0, 13, 0, 14)),
      (K::Ident, "x", (0, 14, 0, 15)),
      (K::Colon, ":", (0, 15, 0, 16)),
      (K::Ident, "integer", (0, 19, 0, 26)),
      (K::RParen, ")", (0, 26, 0, 27)),
      (K::True, "true", (0, 28, 0, 32)),
      (K::RParen, ")", (0, 34, 0, 35)),
    ]
  );
}

#[test]
fn lexer_spans_multiline() {
  assert_eq!(
    spans("(test\n :X (x:\n\n integer) true\n)"),
    [
      (K::LParen, "(", (0, 0, 0, 1)),
      (K::Ident, "test", (0, 1, 0, 5)),
      (K::Colon, ":", (1, 1, 1, 2)),
      (K::Ident, "X", (1, 2, 1, 3)),
      (K::LParen, "(", (1, 4, 1, 5)),
      (K::Ident, "x", (1, 5, 1, 6)),
      (K::Colon, ":", (1, 6, 1, 7)),
      (K::Ident, "integer", (3, 1, 3, 8)),
      (K::RParen, ")", (3, 8, 3, 9)),
      (K::True, "true", (3, 10, 3, 14)),
      (K::RParen, ")", (4, 0, 4, 1)),
    ]
  );
}

const CASES: usize = 1000;

const KEYWORDS: &[&str] = &[
  "let",
  "let*",
  "lambda",
  "module",
  "interface",
  "use",
  "defun",
  "defconst",
  "defcap",
  "defpact",
  "defschema",
  "deftable",
  "bless",
  "implements",
  "true",
  "false",
  "step",
  "step-with-rollback",
];

struct Gen(fastrand::Rng);

impl Gen {
  fn new(seed: u64) -> Self {
    Self(fastrand::Rng::with_seed(seed))
  }

  fn range(&mut self, lo: usize, hi: usize) -> usize {
    self.0.usize(lo..=hi)
  }

  fn alpha_num(&mut self) -> char {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    CHARS[self.0.usize(..CHARS.len())] as char
  }

  fn alpha_nums(&mut self, lo: usize, hi: usize) -> String {
    let n = self.range(lo, hi);
    (0..n).map(|_| self.alpha_num()).collect()
  }

  /// `identGen`: a letter, then up to six letters, digits or dashes; never
  /// a keyword.
  fn ident(&mut self) -> String {
    loop {
      let mut s = String::new();
      s.push(self.0.alphabetic());
      for _ in 0..self.range(0, 6) {
        s.push(if self.0.bool() { '-' } else { self.alpha_num() });
      }
      if !KEYWORDS.contains(&s.as_str()) {
        return s;
      }
    }
  }

  fn maybe<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> Option<T> {
    if self.0.bool() { Some(f(self)) } else { None }
  }

  fn list<T>(&mut self, lo: usize, hi: usize, mut f: impl FnMut(&mut Self) -> T) -> Vec<T> {
    let n = self.range(lo, hi);
    (0..n).map(|_| f(self)).collect()
  }

  fn module_name(&mut self) -> String {
    let name = self.ident();
    match self.maybe(Self::ident) {
      Some(ns) => format!("{ns}.{name}"),
      None => name,
    }
  }

  fn qualified_name(&mut self) -> String {
    let name = self.ident();
    format!("{}.{name}", self.module_name())
  }

  /// `parsedNameGen`: qualified, bare or dynamic.
  fn parsed_name(&mut self) -> String {
    match self.range(0, 2) {
      0 => self.qualified_name(),
      1 => self.ident(),
      _ => format!("{}::{}", self.ident(), self.ident()),
    }
  }

  fn parsed_ty_name(&mut self) -> String {
    if self.0.bool() {
      self.qualified_name()
    } else {
      self.ident()
    }
  }

  /// A module hash in its text form.
  fn hash_text(&mut self) -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    (0..43).map(|_| CHARS[self.0.usize(..CHARS.len())] as char).collect()
  }

  fn ty(&mut self, depth: usize) -> Ty {
    const PRIMS: &[&str] = &["integer", "decimal", "bool", "string", "guard", "time", "unit"];
    if depth == 0 || self.0.bool() {
      return Ty::Named(PRIMS[self.0.usize(..PRIMS.len())].to_owned());
    }
    match self.range(0, 7) {
      0 => Ty::List(Box::new(self.ty(depth - 1))),
      1 => Ty::Named("list".to_owned()),
      2 => Ty::ModRef(self.list(1, 5, Self::module_name)),
      3 => Ty::Named("guard".to_owned()),
      4 => Ty::Named("keyset".to_owned()),
      5 => Ty::Object(self.parsed_ty_name()),
      6 => Ty::Named("time".to_owned()),
      _ => Ty::Named("object".to_owned()),
    }
  }

  fn marg(&mut self) -> MArg {
    MArg {
      name: self.ident(),
      ty: self.maybe(|g| g.ty(3)),
    }
  }

  /// `decimalGen` as the reference's `Pretty Literal` shows it: with all
  /// its places, or `n.0` when it is integral.
  fn decimal(&mut self) -> String {
    let places = self.range(0, 255);
    let mantissa = self.0.i64(-1000..=1000);
    let digits = format!("{:0>width$}", mantissa.unsigned_abs(), width = places + 1);
    let (whole, fraction) = digits.split_at(digits.len() - places);
    let sign = if mantissa < 0 { "-" } else { "" };
    if fraction.bytes().all(|b| b == b'0') {
      format!("{sign}{whole}.0")
    } else {
      format!("{sign}{whole}.{fraction}")
    }
  }

  fn constant(&mut self) -> Expr {
    Expr::Lit(match self.range(0, 4) {
      0 => format!("\"{}\"", self.alpha_nums(1, 64)),
      1 => self.0.i64(-10000..=10000).to_string(),
      2 => self.decimal(),
      3 => "()".to_owned(),
      _ => if self.0.bool() { "true" } else { "false" }.to_owned(),
    })
  }

  fn expr(&mut self, depth: usize) -> Expr {
    if depth == 0 || self.range(0, 2) < 2 {
      return if self.0.bool() {
        Expr::Var(self.parsed_name())
      } else {
        self.constant()
      };
    }
    let d = depth - 1;
    match self.range(0, 3) {
      0 => Expr::App(Box::new(self.expr(d)), self.list(0, 8, |g| g.expr(d))),
      1 => Expr::List(self.list(1, 8, |g| g.expr(d))),
      2 => Expr::Lam(self.list(0, 8, Self::marg), self.list(1, 8, |g| g.expr(d))),
      _ => Expr::Let(
        self.0.bool(),
        self.list(1, 8, |g| (g.marg(), g.expr(d))),
        self.list(1, 8, |g| g.expr(d)),
      ),
    }
  }

  /// `exprGenNoStringLit`: a body's first expression, which a string
  /// literal would make a docstring.
  fn expr_no_string(&mut self) -> Expr {
    loop {
      let e = self.expr(3);
      if !matches!(&e, Expr::Lit(l) if l.starts_with('"')) {
        return e;
      }
    }
  }

  fn body(&mut self) -> Vec<Expr> {
    let mut out = vec![self.expr_no_string()];
    out.extend(self.list(0, 5, |g| g.expr(3)));
    out
  }

  fn doc(&mut self) -> Option<String> {
    if self.0.bool() {
      Some(self.alpha_nums(0, 20))
    } else {
      None
    }
  }

  fn def(&mut self) -> Def {
    match self.range(0, 5) {
      0 => Def::Defun {
        spec: self.marg(),
        args: self.list(1, 5, Self::marg),
        body: self.body(),
        doc: self.doc(),
      },
      1 => Def::Defcap {
        spec: self.marg(),
        args: self.list(1, 5, Self::marg),
        body: self.body(),
        doc: self.doc(),
        meta: self.maybe(Self::meta),
      },
      2 => Def::Defpact {
        spec: self.marg(),
        args: self.list(1, 5, Self::marg),
        steps: self.list(1, 5, |g| (g.expr(3), g.maybe(|g| g.expr(3)))),
        doc: self.doc(),
      },
      3 => self.defschema(),
      4 => Def::Deftable {
        name: self.ident(),
        schema: self.parsed_name(),
        doc: self.maybe(|g| g.alpha_nums(0, 20)),
      },
      _ => self.defconst(),
    }
  }

  fn defschema(&mut self) -> Def {
    Def::Defschema {
      name: self.ident(),
      fields: self.list(1, 5, |g| (g.ident(), g.ty(3))),
      doc: self.doc(),
    }
  }

  fn defconst(&mut self) -> Def {
    Def::Defconst {
      spec: self.marg(),
      value: self.expr(3),
      doc: self.maybe(|g| g.alpha_nums(0, 20)),
    }
  }

  fn meta(&mut self) -> Meta {
    if self.0.bool() {
      Meta::Event
    } else {
      Meta::Managed(self.ident(), self.parsed_name())
    }
  }

  fn import(&mut self) -> Import {
    Import {
      module: self.module_name(),
      hash: self.maybe(Self::hash_text),
      names: self.maybe(|g| g.list(0, 5, Self::ident)),
    }
  }

  fn ext(&mut self) -> Ext {
    match self.range(0, 2) {
      0 => Ext::Bless(self.hash_text()),
      1 => Ext::Use(self.import()),
      _ => Ext::Implements(self.module_name()),
    }
  }

  fn if_def(&mut self) -> Def {
    match self.range(0, 4) {
      0 => Def::Defun {
        spec: self.marg(),
        args: self.list(1, 5, Self::marg),
        body: Vec::new(),
        doc: self.doc(),
      },
      1 => Def::Defcap {
        spec: self.marg(),
        args: self.list(1, 5, Self::marg),
        body: Vec::new(),
        doc: self.doc(),
        meta: self.maybe(Self::meta),
      },
      2 => self.defschema(),
      3 => Def::Defpact {
        spec: self.marg(),
        args: self.list(1, 5, Self::marg),
        steps: Vec::new(),
        doc: self.doc(),
      },
      _ => self.defconst(),
    }
  }

  fn top_level(&mut self) -> Top {
    match self.range(0, 2) {
      0 => Top::Term(self.expr(4)),
      1 => Top::Module {
        name: self.ident(),
        governance: if self.0.bool() {
          Governance::Keyset(self.ident())
        } else {
          Governance::Cap(self.ident())
        },
        exts: self.list(1, 5, Self::ext),
        defs: self.list(1, 5, Self::def),
        doc: self.doc(),
      },
      _ => Top::Interface {
        name: self.ident(),
        defs: self.list(1, 5, Self::if_def),
        imports: self.list(0, 5, Self::import),
        doc: self.doc(),
      },
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Ty {
  Named(String),
  List(Box<Ty>),
  ModRef(Vec<String>),
  Object(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MArg {
  name: String,
  ty: Option<Ty>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Expr {
  Var(String),
  /// A literal as written.
  Lit(String),
  App(Box<Expr>, Vec<Expr>),
  List(Vec<Expr>),
  Lam(Vec<MArg>, Vec<Expr>),
  /// `let*` when sequential.
  Let(bool, Vec<(MArg, Expr)>, Vec<Expr>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Meta {
  Event,
  Managed(String, String),
}

/// A definition; an interface's functions have no body and its pacts no
/// steps.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Def {
  Defun {
    spec: MArg,
    args: Vec<MArg>,
    body: Vec<Expr>,
    doc: Option<String>,
  },
  Defcap {
    spec: MArg,
    args: Vec<MArg>,
    body: Vec<Expr>,
    doc: Option<String>,
    meta: Option<Meta>,
  },
  Defpact {
    spec: MArg,
    args: Vec<MArg>,
    steps: Vec<(Expr, Option<Expr>)>,
    doc: Option<String>,
  },
  Defschema {
    name: String,
    fields: Vec<(String, Ty)>,
    doc: Option<String>,
  },
  Deftable {
    name: String,
    schema: String,
    doc: Option<String>,
  },
  Defconst {
    spec: MArg,
    value: Expr,
    doc: Option<String>,
  },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Import {
  module: String,
  hash: Option<String>,
  names: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Ext {
  Bless(String),
  Use(Import),
  Implements(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Governance {
  Keyset(String),
  Cap(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Top {
  Term(Expr),
  Module {
    name: String,
    governance: Governance,
    exts: Vec<Ext>,
    defs: Vec<Def>,
    doc: Option<String>,
  },
  Interface {
    name: String,
    defs: Vec<Def>,
    imports: Vec<Import>,
    doc: Option<String>,
  },
}

// Rendering, as the reference's `Pretty` instances for its parse tree lay
// it out.

fn join<T>(items: &[T], sep: &str, f: impl Fn(&T) -> String) -> String {
  items.iter().map(f).collect::<Vec<_>>().join(sep)
}

impl Ty {
  fn render(&self) -> String {
    match self {
      Self::Named(n) => n.clone(),
      Self::List(t) => format!("[{}]", t.render()),
      Self::ModRef(ms) => format!("module{{{}}}", ms.join(", ")),
      Self::Object(n) => format!("object{{{n}}}"),
    }
  }
}

impl MArg {
  fn render(&self) -> String {
    match &self.ty {
      Some(t) => format!("{}:{}", self.name, t.render()),
      None => self.name.clone(),
    }
  }
}

impl Expr {
  fn render(&self) -> String {
    match self {
      Self::Var(n) | Self::Lit(n) => n.clone(),
      Self::App(head, args) => {
        let mut parts = vec![head.render()];
        parts.extend(args.iter().map(Self::render));
        format!("({})", parts.join(" "))
      },
      Self::List(items) => format!("[{}]", join(items, ", ", Self::render)),
      Self::Lam(params, body) => format!(
        "(lambda ({}) {})",
        join(params, " ", MArg::render),
        join(body, " ", Self::render)
      ),
      Self::Let(star, binders, body) => format!(
        "(let{} ({}) {})",
        if *star { "*" } else { "" },
        join(binders, " ", |(m, e)| format!("({} {})", m.render(), e.render())),
        join(body, " ", Self::render)
      ),
    }
  }
}

fn doc_ann(doc: Option<&String>) -> String {
  doc.map_or_else(String::new, |d| format!("\n  @doc \"{d}\""))
}

impl Def {
  fn render(&self) -> String {
    let body = |b: &[Expr]| join(b, "\n  ", Expr::render);
    match self {
      Self::Defun {
        spec,
        args,
        body: b,
        doc,
      } if b.is_empty() => format!(
        "(defun {} ({}){})",
        spec.render(),
        join(args, " ", MArg::render),
        doc_ann(doc.as_ref())
      ),
      Self::Defun {
        spec,
        args,
        body: b,
        doc,
      } => format!(
        "(defun {} ({}){}\n  {})",
        spec.render(),
        join(args, " ", MArg::render),
        doc_ann(doc.as_ref()),
        body(b)
      ),
      Self::Defcap {
        spec,
        args,
        body: b,
        doc,
        meta,
      } => {
        let meta = match meta {
          None => String::new(),
          Some(Meta::Event) => "\n  @event".to_owned(),
          Some(Meta::Managed(p, f)) => format!("\n  @managed {p} {f}"),
        };
        let body = if b.is_empty() {
          String::new()
        } else {
          format!("\n  {}", body(b))
        };
        format!(
          "(defcap {} ({}){}{meta}{body})",
          spec.render(),
          join(args, " ", MArg::render),
          doc_ann(doc.as_ref())
        )
      },
      Self::Defpact { spec, args, steps, doc } => {
        let steps = join(steps, "\n  ", |(e, rb)| match rb {
          None => format!("(step {})", e.render()),
          Some(r) => format!("(step-with-rollback {} {})", e.render(), r.render()),
        });
        let steps = if steps.is_empty() {
          steps
        } else {
          format!("\n  {steps}")
        };
        format!(
          "(defpact {} ({}){}{steps})",
          spec.render(),
          join(args, " ", MArg::render),
          doc_ann(doc.as_ref())
        )
      },
      Self::Defschema { name, fields, doc } => format!(
        "(defschema {name}{}\n  {})",
        doc_ann(doc.as_ref()),
        join(fields, "\n  ", |(n, t)| format!("{n}: {}", t.render()))
      ),
      Self::Deftable { name, schema, doc } => {
        format!("(deftable {name}:{{{schema}}}{})", doc_ann(doc.as_ref()))
      },
      Self::Defconst { spec, value, doc } => {
        format!(
          "(defconst {}\n  {}{})",
          spec.render(),
          value.render(),
          doc_ann(doc.as_ref())
        )
      },
    }
  }
}

impl Import {
  fn render(&self) -> String {
    let mut out = format!("(use {}", self.module);
    if let Some(h) = &self.hash {
      out.push_str(" \"");
      out.push_str(h);
      out.push('"');
    }
    if let Some(names) = &self.names {
      out.push_str(" [");
      out.push_str(&names.join(" "));
      out.push(']');
    }
    out.push(')');
    out
  }
}

impl Top {
  fn render(&self) -> String {
    match self {
      Self::Term(e) => e.render(),
      Self::Module {
        name,
        governance,
        exts,
        defs,
        doc,
      } => {
        let governance = match governance {
          Governance::Keyset(k) => format!("\"{k}\""),
          Governance::Cap(c) => c.clone(),
        };
        let exts = join(exts, "", |e| {
          format!(
            "\n  {}",
            match e {
              Ext::Bless(h) => format!("(bless \"{h}\")"),
              Ext::Use(i) => i.render(),
              Ext::Implements(m) => format!("(implements {m})"),
            }
          )
        });
        format!(
          "(module {name} {governance}{}{exts}\n  {})",
          doc_ann(doc.as_ref()),
          join(defs, "\n  ", Def::render)
        )
      },
      Self::Interface {
        name,
        defs,
        imports,
        doc,
      } => format!(
        "(interface {name}{}{}\n  {})",
        doc_ann(doc.as_ref()),
        join(imports, "", |i| format!("\n  {}", i.render())),
        join(defs, "\n  ", Def::render)
      ),
    }
  }
}

// Reading our tree back into the generator's structure.

fn text(t: Option<ast::SyntaxToken<'_>>) -> String {
  t.map_or_else(String::new, |t| t.text().to_owned())
}

fn name_text(parts: Option<NameParts<'_>>) -> String {
  match parts {
    None => String::new(),
    Some(NameParts::Bare(n)) => n.text().to_owned(),
    Some(NameParts::Qualified {
      namespace,
      module,
      name,
    }) => match namespace {
      Some(ns) => format!("{}.{}.{}", ns.text(), module.text(), name.text()),
      None => format!("{}.{}", module.text(), name.text()),
    },
    Some(NameParts::Dynamic { reference, name }) => format!("{}::{}", reference.text(), name.text()),
  }
}

fn module_ref(m: Option<ast::ModuleRef<'_>>) -> String {
  match m.map(ast::ModuleRef::parts) {
    Some((Some(ns), Some(n))) => format!("{}.{}", ns.text(), n.text()),
    Some((None, n)) => text(n),
    _ => String::new(),
  }
}

fn read_ty(t: Option<ast::Type<'_>>) -> Option<Ty> {
  Some(match t? {
    ast::Type::Named(n) => Ty::Named(n.text().to_owned()),
    l @ ast::Type::List(_) => Ty::List(Box::new(read_ty(l.element())?)),
    m @ ast::Type::ModRef(_) => Ty::ModRef(m.interfaces().map(|r| module_ref(Some(r))).collect()),
    ast::Type::Schema { schema, .. } => Ty::Object(name_text(schema.parts())),
    ast::Type::App(app) => Ty::Named(app.syntax().text().to_owned()),
  })
}

fn read_param(p: ast::Param<'_>) -> MArg {
  MArg {
    name: text(p.name()),
    ty: read_ty(p.ty()),
  }
}

/// A definition's name and return type, as one `MArg`.
fn read_spec(name: Option<ast::SyntaxToken<'_>>, ty: Option<ast::Type<'_>>) -> MArg {
  MArg {
    name: text(name),
    ty: read_ty(ty),
  }
}

fn read_expr(e: ast::Expr<'_>) -> Expr {
  match e {
    ast::Expr::Var(v) => Expr::Var(name_text(v.parts())),
    ast::Expr::Integer(_) | ast::Expr::Decimal(_) | ast::Expr::String(_) | ast::Expr::Bool(_) | ast::Expr::Unit(_) => {
      Expr::Lit(e.syntax().text().to_owned())
    },
    ast::Expr::List(l) => Expr::List(l.items().map(read_expr).collect()),
    ast::Expr::App(a) => Expr::App(
      Box::new(a.head().map_or(Expr::Lit(String::new()), read_expr)),
      a.args().map(read_expr).collect(),
    ),
    ast::Expr::Lambda(l) => Expr::Lam(l.params().map(read_param).collect(), l.body().map(read_expr).collect()),
    ast::Expr::Let(l) => Expr::Let(
      l.is_sequential(),
      l.binders()
        .map(|b| {
          (
            b.param().map_or(
              MArg {
                name: String::new(),
                ty: None,
              },
              read_param,
            ),
            b.value().map_or(Expr::Lit(String::new()), read_expr),
          )
        })
        .collect(),
      l.body().map(read_expr).collect(),
    ),
    ast::Expr::Object(_) | ast::Expr::Binding(_) | ast::Expr::Match(_) => {
      Expr::Lit(format!("unexpected {:?}", e.syntax().kind()))
    },
  }
}

/// A `@doc` annotation's text; `None` for none, and a marker for a bare
/// docstring, which the generator never writes.
fn read_doc(node: ast::SyntaxNode<'_>, doc: Option<ast::SyntaxToken<'_>>) -> Option<String> {
  let doc = doc?.string_value();
  if node.child(K::DocAnnotation).is_some() {
    doc
  } else {
    Some("<docstring>".to_owned())
  }
}

fn read_def(item: ModuleItem<'_>) -> Option<Def> {
  Some(match item {
    ModuleItem::Defun(d) => Def::Defun {
      spec: read_spec(d.name(), d.return_type()),
      args: d.params().map(read_param).collect(),
      body: d.body().map(read_expr).collect(),
      doc: read_doc(d.syntax(), d.docs()),
    },
    ModuleItem::Defcap(d) => Def::Defcap {
      spec: read_spec(d.name(), d.return_type()),
      args: d.params().map(read_param).collect(),
      body: d.body().map(read_expr).collect(),
      doc: read_doc(d.syntax(), d.docs()),
      meta: d.meta().map(|m| match m {
        CapMeta::Event => Meta::Event,
        CapMeta::Managed { param, manager } => {
          Meta::Managed(text(param), name_text(manager.and_then(ast::Name::parts)))
        },
      }),
    },
    ModuleItem::Defpact(d) => Def::Defpact {
      spec: read_spec(d.name(), d.return_type()),
      args: d.params().map(read_param).collect(),
      steps: d
        .steps()
        .map(|s| {
          let exprs: Vec<Expr> = match s {
            PactStep::Step(s) => s.exprs().map(read_expr).collect(),
            PactStep::WithRollback(s) => s.exprs().map(read_expr).collect(),
          };
          match (s, exprs.as_slice()) {
            (PactStep::Step(_), [e]) => (e.clone(), None),
            (PactStep::WithRollback(_), [e, r]) => (e.clone(), Some(r.clone())),
            _ => (Expr::Lit(format!("unexpected step {exprs:?}")), None),
          }
        })
        .collect(),
      doc: read_doc(d.syntax(), d.docs()),
    },
    ModuleItem::Defschema(d) => Def::Defschema {
      name: text(d.name()),
      fields: d
        .fields()
        .map(|f| (text(f.name()), read_ty(f.ty()).unwrap_or(Ty::Named(String::new()))))
        .collect(),
      doc: read_doc(d.syntax(), d.docs()),
    },
    ModuleItem::Deftable(d) => Def::Deftable {
      name: text(d.name()),
      schema: name_text(d.schema().and_then(ast::Name::parts)),
      doc: read_doc(d.syntax(), d.docs()),
    },
    ModuleItem::Defconst(d) => Def::Defconst {
      spec: read_spec(d.name(), d.ty()),
      value: d.value().map_or(Expr::Lit(String::new()), read_expr),
      doc: read_doc(d.syntax(), d.docs()),
    },
    ModuleItem::Use(_)
    | ModuleItem::Implements(_)
    | ModuleItem::Bless(_)
    | ModuleItem::Defcircuit(_)
    | ModuleItem::Defledger(_)
    | ModuleItem::Definit(_)
    | ModuleItem::Defenum(_) => return None,
  })
}

fn read_import(u: ast::Use<'_>) -> Import {
  Import {
    module: module_ref(u.module()),
    hash: u.hash().and_then(ast::SyntaxToken::string_value),
    names: u.imports().map(|i| i.map(|t| t.text().to_owned()).collect()),
  }
}

fn read_top(item: ast::Item<'_>) -> Top {
  match item {
    ast::Item::Expr(e) => Top::Term(read_expr(e)),
    ast::Item::Module(m) => {
      let governance = m.governance().map_or(Governance::Cap(String::new()), |g| {
        if g.kind() == K::String {
          Governance::Keyset(g.string_value().unwrap_or_default())
        } else {
          Governance::Cap(g.text().to_owned())
        }
      });
      let mut exts = Vec::new();
      let mut defs = Vec::new();
      for i in m.items() {
        match i {
          ModuleItem::Use(u) => exts.push(Ext::Use(read_import(u))),
          ModuleItem::Implements(i) => exts.push(Ext::Implements(module_ref(i.interface()))),
          ModuleItem::Bless(b) => exts.push(Ext::Bless(
            b.hash().and_then(ast::SyntaxToken::string_value).unwrap_or_default(),
          )),
          d => defs.extend(read_def(d)),
        }
      }
      Top::Module {
        name: text(m.name()),
        governance,
        exts,
        defs,
        doc: read_doc(m.syntax(), m.docs()),
      }
    },
    ast::Item::Interface(i) => {
      let mut imports = Vec::new();
      let mut defs = Vec::new();
      for item in i.items() {
        match item {
          ModuleItem::Use(u) => imports.push(read_import(u)),
          d => defs.extend(read_def(d)),
        }
      }
      Top::Interface {
        name: text(i.name()),
        defs,
        imports,
        doc: read_doc(i.syntax(), i.docs()),
      }
    },
    other => Top::Term(Expr::Lit(format!("unexpected {other:?}"))),
  }
}

/// A token of the lexer roundtrip and its source text.
fn token(g: &mut Gen) -> (K, String) {
  const FIXED: &[(K, &str)] = &[
    (K::Let, "let"),
    (K::LetStar, "let*"),
    (K::Lambda, "lambda"),
    (K::ModuleKw, "module"),
    (K::InterfaceKw, "interface"),
    (K::UseKw, "use"),
    (K::DefunKw, "defun"),
    (K::DefconstKw, "defconst"),
    (K::DefcapKw, "defcap"),
    (K::DefpactKw, "defpact"),
    (K::DefschemaKw, "defschema"),
    (K::DeftableKw, "deftable"),
    (K::BlessKw, "bless"),
    (K::ImplementsKw, "implements"),
    (K::LBrace, "{"),
    (K::RBrace, "}"),
    (K::LParen, "("),
    (K::RParen, ")"),
    (K::LBracket, "["),
    (K::RBracket, "]"),
    (K::Comma, ","),
    (K::Colon, ":"),
    (K::Dot, "."),
    (K::True, "true"),
    (K::False, "false"),
  ];
  match g.range(0, FIXED.len() + 2) {
    i if i < FIXED.len() => (FIXED[i].0, FIXED[i].1.to_owned()),
    i if i == FIXED.len() => (K::Ident, g.ident()),
    i if i == FIXED.len() + 1 => (K::Number, g.0.i64(-1000..=1000).to_string()),
    _ => (K::String, format!("\"{}\"", g.alpha_nums(0, 16))),
  }
}

#[test]
fn lexer_roundtrip() {
  let mut g = Gen::new(1);
  for _ in 0..CASES {
    let toks = g.list(0, 10, token);
    let src: String = toks.iter().flat_map(|(_, t)| [t.as_str(), "\n"]).collect();
    let lexed: Vec<(K, String)> = spans(&src).into_iter().map(|(k, t, _)| (k, t.to_owned())).collect();
    assert_eq!(lexed, toks, "{src:?}");
  }
}

fn parse_program(src: &str) -> Vec<Top> {
  let p = parse(src, Entry::Program);
  assert_eq!(p.errors, [], "{src}");
  SourceFile::new(src, &p).items().map(read_top).collect()
}

#[test]
fn parser_roundtrip() {
  let mut g = Gen::new(2);
  for _ in 0..CASES {
    let top = g.top_level();
    let src = top.render();
    assert_eq!(parse_program(&src), [top], "{src}");
  }
}

#[test]
fn source_slices_match_locations() {
  let mut g = Gen::new(3);
  for _ in 0..CASES {
    let tops = g.list(1, 3, Gen::top_level);
    let src = join(&tops, " ", Top::render);
    let p = parse(&src, Entry::Program);
    assert_eq!(p.errors, [], "{src}");
    let slices: Vec<&str> = SourceFile::new(&src, &p)
      .items()
      .map(|i| {
        let node = match i {
          ast::Item::Module(m) => m.syntax(),
          ast::Item::Interface(i) => i.syntax(),
          ast::Item::Expr(e) => e.syntax(),
          other => panic!("{other:?}"),
        };
        node.text()
      })
      .collect();
    assert_eq!(slices.join(" "), src);
  }
}

/// The render/parse test for expressions, through the single-expression
/// entry point.
#[test]
fn expressions_render_and_parse() {
  let mut g = Gen::new(4);
  for _ in 0..CASES {
    let e = g.expr(4);
    let src = e.render();
    let p = parse(&src, Entry::Expr);
    assert_eq!(p.errors, [], "{src}");
    let read: Vec<Expr> = ast::SyntaxNode::root(&src, &p).exprs().map(read_expr).collect();
    assert_eq!(read, [e], "{src}");
  }
}

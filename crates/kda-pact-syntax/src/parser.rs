//! The parser: one recursive-descent pass from tokens to the syntax tree.
//!
//! Every failure names the tokens that would have been accepted at that
//! point. Each set is the reference's expected-token list for the matching
//! grammar position, after every optional construct before it has been
//! ruled out, so the first error renders to the reference's on-chain text.
//! Errors never stop the parser: a failed parenthesised form skips to its
//! closing parenthesis inside an error node, and parsing continues.

use crate::error::{ErrorAt, SyntaxError, SyntaxErrorKind};
use crate::kind::{SyntaxKind as K, TokenSet};
use crate::lexer::{Tokens, lex};
use crate::tree::{Builder, Tree};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
  /// Transaction code: modules, interfaces, `use`, and expressions.
  Program,
  /// A REPL script: a program that may also define functions and constants
  /// at top level.
  Repl,
  /// Exactly one expression.
  Expr,
}

#[derive(Clone, Debug)]
pub struct Parse {
  pub tokens: Tokens,
  pub tree: Tree,
  /// Lexer errors first, then parse errors, each in the order found.
  pub errors: Vec<SyntaxError>,
}

impl Parse {
  /// The error the reference reports: it lexes the whole input before
  /// parsing and stops at its first error.
  #[must_use]
  pub fn consensus_error(&self) -> Option<&SyntaxError> {
    self.errors.first()
  }
}

/// Opt-in syntax extensions. All flags default to `false` so standard Pact
/// 5.4.1 parsing and on-chain error reporting remain bit-for-bit identical.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParseOptions {
  pub extended_types: bool,
  pub syntax_sugars: bool,
}

impl ParseOptions {
  #[must_use]
  pub const fn extended() -> Self {
    Self {
      extended_types: true,
      syntax_sugars: true,
    }
  }
}

#[must_use]
pub fn parse(src: &str, entry: Entry) -> Parse {
  parse_with(src, entry, ParseOptions::default())
}

#[must_use]
pub fn parse_with(src: &str, entry: Entry, options: ParseOptions) -> Parse {
  let (tokens, lex_errors) = lex(src);
  let sig: Vec<u32> = (0..tokens.len())
    .filter(|&i| !tokens.kinds[i].is_trivia())
    .map(to_u32)
    .collect();
  let mut errors: Vec<SyntaxError> = lex_errors
    .iter()
    .map(|e| SyntaxError {
      kind: SyntaxErrorKind::Lex(e.kind),
      at: ErrorAt::Offset(e.at),
    })
    .collect();
  let mut p = Parser {
    kinds: &tokens.kinds,
    src,
    tokens: &tokens,
    sig,
    pos: 0,
    b: Builder::new(tokens.len() / 2 + 1),
    errors: Vec::new(),
    options,
  };
  p.source_file(entry);
  let Parser {
    b,
    errors: parse_errors,
    ..
  } = p;
  errors.extend(parse_errors);
  Parse {
    tree: b.tree,
    tokens,
    errors,
  }
}

fn to_u32(i: usize) -> u32 {
  u32::try_from(i).unwrap_or(u32::MAX)
}

const fn set(kinds: &[K]) -> TokenSet {
  TokenSet::new(kinds)
}

const EXPR_START: TokenSet = set(&[
  K::True,
  K::False,
  K::LBrace,
  K::LParen,
  K::LBracket,
  K::Ident,
  K::Number,
  K::String,
  K::Tick,
]);
const PAREN_EXPR: TokenSet = EXPR_START.union(set(&[K::Let, K::LetStar, K::Lambda, K::RParen]));
const PAREN_PROGRAM: TokenSet = PAREN_EXPR.union(set(&[K::ModuleKw, K::InterfaceKw, K::UseKw]));
const PAREN_REPL: TokenSet = PAREN_PROGRAM.union(set(&[K::DefunKw, K::DefconstKw]));
const MODULE_ITEM: TokenSet = set(&[
  K::UseKw,
  K::DefunKw,
  K::DefcapKw,
  K::DefconstKw,
  K::DefschemaKw,
  K::DeftableKw,
  K::DefpactKw,
  K::BlessKw,
  K::ImplementsKw,
]);
const INTERFACE_ITEM: TokenSet = set(&[
  K::UseKw,
  K::DefunKw,
  K::DefcapKw,
  K::DefconstKw,
  K::DefschemaKw,
  K::DefpactKw,
]);
const TYPE_START: TokenSet = set(&[K::ModuleKw, K::LBracket, K::Ident]);
const GOVERNANCE: TokenSet = set(&[K::Ident, K::String, K::Tick]);
const STRING_KEY: TokenSet = set(&[K::String, K::Tick]);
const STEP: TokenSet = set(&[K::StepKw, K::StepWithRollbackKw]);
const PROP_START: TokenSet = set(&[
  K::Let,
  K::Lambda,
  K::True,
  K::False,
  K::LBrace,
  K::RBrace,
  K::LParen,
  K::LBracket,
  K::Comma,
  K::Colon,
  K::Ident,
  K::Number,
  K::String,
  K::Tick,
]);
const PROP_IN_PARENS: TokenSet = PROP_START.union(set(&[K::RParen]));
const PROP_IN_BRACKETS: TokenSet = PROP_START.union(set(&[K::RBracket]));
/// The primitive type names a type annotation accepts.
pub const PRIM_TYPES: &[&str] = &[
  "integer", "bool", "unit", "guard", "decimal", "time", "string", "list", "object", "keyset",
];

/// Opt-in extended primitive type names accepted when `ParseOptions::extended_types` is enabled.
pub const EXT_PRIM_TYPES: &[&str] = &[
  "u8",
  "u16",
  "u32",
  "u64",
  "u128",
  "i64",
  "i128",
  "field",
  "bytes16",
  "bytes32",
  "bytes64",
  "pubkey",
  "contract-addr",
  "jubjub-point",
  "counter",
  "nullifier",
];

const EXT_TYPE_CTORS: &[&str] = &[
  "bytes",
  "vec",
  "maybe",
  "either",
  "cell",
  "map",
  "set",
  "list",
  "merkle-tree",
  "historic-merkle-tree",
  "private-tree",
  "nullifier",
];

/// An error was recorded and the current form must be abandoned.
struct Bail;

type PResult = Result<(), Bail>;

enum ModuleItem {
  Def,
  Ext(u32),
}

struct Parser<'a> {
  kinds: &'a [K],
  src: &'a str,
  tokens: &'a Tokens,
  /// Indices of the significant (non-trivia) tokens.
  sig: Vec<u32>,
  pos: usize,
  b: Builder,
  errors: Vec<SyntaxError>,
  options: ParseOptions,
}

impl Parser<'_> {
  fn nth(&self, n: usize) -> Option<K> {
    self.sig.get(self.pos + n).map(|&i| self.kinds[i as usize])
  }

  fn nth_text(&self, n: usize) -> Option<&str> {
    self.sig.get(self.pos + n).map(|&i| self.text(i))
  }

  fn at(&self, kind: K) -> bool {
    self.nth(0) == Some(kind)
  }

  fn at_any(&self, set: TokenSet) -> bool {
    self.nth(0).is_some_and(|k| set.contains(k))
  }

  fn token_index(&self) -> u32 {
    self
      .sig
      .get(self.pos)
      .copied()
      .unwrap_or_else(|| to_u32(self.kinds.len()))
  }

  fn here(&self) -> ErrorAt {
    match self.sig.get(self.pos) {
      Some(&t) => ErrorAt::Token(t),
      None => ErrorAt::Eof,
    }
  }

  fn bump(&mut self) {
    self.pos += 1;
  }

  fn start(&mut self, kind: K) {
    let first = self.token_index();
    self.b.start(kind, first);
  }

  fn finish(&mut self) {
    let end = if self.pos == 0 { 0 } else { self.sig[self.pos - 1] + 1 };
    self.b.finish(end);
  }

  fn token_node(&mut self, kind: K) {
    self.start(kind);
    self.bump();
    self.finish();
  }

  fn error(&mut self, kind: SyntaxErrorKind, at: ErrorAt) {
    self.errors.push(SyntaxError { kind, at });
  }

  fn fail(&mut self, expected: TokenSet) -> PResult {
    let at = self.here();
    self.error(SyntaxErrorKind::Expected(expected), at);
    Err(Bail)
  }

  fn expect(&mut self, kind: K, expected: TokenSet) -> PResult {
    if self.at(kind) {
      self.bump();
      Ok(())
    } else {
      self.fail(expected)
    }
  }

  fn expect_one(&mut self, kind: K) -> PResult {
    self.expect(kind, TokenSet::new(&[kind]))
  }

  fn text(&self, token: u32) -> &str {
    self.tokens.text(self.src, token as usize)
  }

  /// Parses a parenthesised form whose `(` is the current token. If `body`
  /// fails, the rest of the form up to its matching `)` goes into an error
  /// node and the form still closes.
  fn paren(&mut self, kind: K, body: impl FnOnce(&mut Self) -> PResult) {
    let depth = self.b.depth();
    self.start(kind);
    self.bump();
    if body(self).is_err() {
      self.recover(depth + 1);
    }
    self.finish();
  }

  fn recover(&mut self, depth: usize) {
    while self.b.depth() > depth {
      self.finish();
    }
    self.start(K::Error);
    let mut level = 0u32;
    while let Some(k) = self.nth(0) {
      match k {
        K::LParen => level += 1,
        K::RParen if level == 0 => break,
        K::RParen => level -= 1,
        _ => {},
      }
      self.bump();
    }
    self.finish();
    if self.at(K::RParen) {
      self.bump();
    }
  }

  // Top level.

  fn source_file(&mut self, entry: Entry) {
    self.b.start(K::SourceFile, 0);
    let depth = self.b.depth();
    match entry {
      Entry::Expr => {
        if self.expr().is_err() {
          self.unwind(depth);
        }
        if self.nth(0).is_some() {
          self.trailing_input();
        }
      },
      Entry::Program | Entry::Repl => {
        while let Some(k) = self.nth(0) {
          let before = self.pos;
          if k == K::LParen {
            self.top_paren(entry == Entry::Repl);
          } else if EXPR_START.contains(k) {
            if self.expr().is_err() {
              self.unwind(depth);
            }
          } else {
            self.trailing_input();
          }
          if self.pos == before {
            self.bump();
          }
        }
      },
    }
    while self.b.depth() > 0 {
      self.b.finish(to_u32(self.kinds.len()));
    }
  }

  fn unwind(&mut self, depth: usize) {
    while self.b.depth() > depth {
      self.finish();
    }
  }

  /// Input after the last complete top-level form.
  fn trailing_input(&mut self) {
    let at = self.here();
    let kind = if self.at(K::RParen) {
      SyntaxErrorKind::TooManyCloseParens
    } else {
      SyntaxErrorKind::UnexpectedInput
    };
    self.error(kind, at);
    self.start(K::Error);
    while self.nth(0).is_some() && !self.at(K::LParen) && !self.at_any(EXPR_START) {
      self.bump();
    }
    self.finish();
  }

  fn top_paren(&mut self, repl: bool) {
    match self.nth(1) {
      Some(K::ModuleKw) => self.paren(K::Module, Self::module_body),
      Some(K::InterfaceKw) => self.paren(K::Interface, Self::interface_body),
      Some(K::UseKw) => self.paren(K::Use, Self::use_body),
      Some(K::DefunKw) if repl => self.paren(K::Defun, |p| {
        p.defun_body()?;
        p.expect_one(K::RParen)
      }),
      Some(K::DefconstKw) if repl => self.paren(K::Defconst, |p| {
        p.defconst_body()?;
        p.expect_one(K::RParen)
      }),
      _ => self.paren_expr(if repl { PAREN_REPL } else { PAREN_PROGRAM }),
    }
  }

  // Modules and interfaces.

  fn module_body(&mut self) -> PResult {
    self.bump();
    self.expect_one(K::Ident)?;
    if self.at_any(GOVERNANCE) {
      self.token_node(K::Governance);
    } else {
      self.fail(GOVERNANCE)?;
    }
    self.doc_or_model()?;
    if !self.at(K::LParen) {
      return self.fail(set(&[K::LParen]));
    }
    let mut defs = 0;
    let mut first_ext = None;
    while self.at(K::LParen) {
      match self.module_item() {
        ModuleItem::Def => defs += 1,
        ModuleItem::Ext(at) => {
          first_ext.get_or_insert(at);
        },
      }
    }
    if defs == 0 {
      let at = first_ext.map_or(ErrorAt::Eof, ErrorAt::Token);
      self.error(SyntaxErrorKind::NoDefinitions, at);
    }
    self.expect_one(K::RParen)
  }

  fn module_item(&mut self) -> ModuleItem {
    let open = self.token_index();
    let close = |p: &mut Self| p.expect_one(K::RParen);
    match self.nth(1) {
      Some(K::UseKw) => {
        self.paren(K::Use, Self::use_body);
        return ModuleItem::Ext(open);
      },
      Some(K::ImplementsKw) => {
        self.paren(K::Implements, |p| {
          p.bump();
          p.module_ref()?;
          close(p)
        });
        return ModuleItem::Ext(open);
      },
      Some(K::BlessKw) => {
        self.paren(K::Bless, |p| {
          p.bump();
          if !p.at_any(STRING_KEY) {
            return p.fail(STRING_KEY);
          }
          p.bump();
          close(p)
        });
        return ModuleItem::Ext(open);
      },
      Some(K::DefunKw) => self.paren(K::Defun, |p| {
        p.defun_body()?;
        close(p)
      }),
      Some(K::DefcapKw) => self.paren(K::Defcap, |p| {
        p.defcap_body()?;
        close(p)
      }),
      Some(K::DefconstKw) => self.paren(K::Defconst, |p| {
        p.defconst_body()?;
        close(p)
      }),
      Some(K::DefschemaKw) => self.paren(K::Defschema, |p| {
        p.defschema_body()?;
        close(p)
      }),
      Some(K::DeftableKw) => self.paren(K::Deftable, |p| {
        p.deftable_body()?;
        close(p)
      }),
      Some(K::DefpactKw) => self.paren(K::Defpact, |p| {
        p.defpact_body()?;
        close(p)
      }),
      Some(K::Ident) if self.options.syntax_sugars => match self.nth_text(1) {
        Some("defcircuit") => self.paren(K::Defcircuit, |p| {
          p.defcircuit_body()?;
          close(p)
        }),
        Some("definit") => self.paren(K::Definit, |p| {
          p.definit_body()?;
          close(p)
        }),
        Some("defledger") => self.paren(K::Defledger, |p| {
          p.defledger_body()?;
          close(p)
        }),
        Some("defenum") => self.paren(K::Defenum, |p| {
          p.defenum_body()?;
          close(p)
        }),
        _ => self.paren(K::Error, |p| p.fail(MODULE_ITEM)),
      },
      _ => self.paren(K::Error, |p| p.fail(MODULE_ITEM)),
    }
    ModuleItem::Def
  }

  fn interface_body(&mut self) -> PResult {
    self.bump();
    self.expect_one(K::Ident)?;
    self.doc_or_model()?;
    if !self.at(K::LParen) {
      return self.fail(set(&[K::LParen]));
    }
    loop {
      self.interface_item();
      if self.at(K::LParen) {
        continue;
      }
      return self.expect(K::RParen, set(&[K::LParen, K::RParen]));
    }
  }

  fn interface_item(&mut self) {
    let close = |p: &mut Self| p.expect_one(K::RParen);
    match self.nth(1) {
      Some(K::UseKw) => self.paren(K::Use, Self::use_body),
      Some(K::DefunKw) => self.paren(K::Defun, |p| {
        p.def_header()?;
        p.doc_or_model()?;
        close(p)
      }),
      Some(K::DefcapKw) => self.paren(K::Defcap, |p| {
        p.def_header()?;
        p.doc_or_model()?;
        p.cap_meta()?;
        close(p)
      }),
      Some(K::DefconstKw) => self.paren(K::Defconst, |p| {
        p.defconst_body()?;
        close(p)
      }),
      Some(K::DefschemaKw) => self.paren(K::Defschema, |p| {
        p.defschema_body()?;
        close(p)
      }),
      Some(K::DefpactKw) => self.paren(K::Defpact, |p| {
        p.def_header()?;
        p.doc_or_model()?;
        close(p)
      }),
      _ => self.paren(K::Error, |p| p.fail(INTERFACE_ITEM)),
    }
  }

  fn use_body(&mut self) -> PResult {
    self.bump();
    self.module_ref()?;
    if self.at(K::String) {
      self.bump();
    }
    if self.at(K::LBracket) {
      self.start(K::ImportList);
      self.bump();
      loop {
        match self.nth(0) {
          Some(K::Ident) => self.bump(),
          Some(K::RBracket) => {
            self.bump();
            break;
          },
          _ => return self.fail(set(&[K::RBracket, K::Ident])),
        }
      }
      self.finish();
    }
    self.expect_one(K::RParen)
  }

  /// `name` or `namespace.name`.
  fn module_ref(&mut self) -> PResult {
    self.start(K::ModuleRef);
    self.expect_one(K::Ident)?;
    if self.at(K::Dot) {
      self.bump();
      self.expect_one(K::Ident)?;
    }
    self.finish();
    Ok(())
  }

  /// `name`, `module.name`, `namespace.module.name`, or `ref::name`.
  fn parsed_name(&mut self, kind: K) -> PResult {
    self.start(kind);
    self.expect_one(K::Ident)?;
    self.name_tail(true)?;
    self.finish();
    Ok(())
  }

  fn name_tail(&mut self, dynamic: bool) -> PResult {
    if self.at(K::Dot) {
      self.bump();
      self.expect_one(K::Ident)?;
      if self.at(K::Dot) {
        self.bump();
        self.expect_one(K::Ident)?;
      }
    } else if dynamic && self.at(K::DynAcc) {
      self.bump();
      self.expect_one(K::Ident)?;
    }
    Ok(())
  }

  // Definitions.

  /// `defun name [: type] (params)`, shared by every function-like form.
  fn def_header(&mut self) -> PResult {
    self.bump();
    self.expect_one(K::Ident)?;
    self.type_ann()?;
    if !self.at(K::LParen) {
      return self.fail(set(&[K::LParen]));
    }
    self.paren(K::ParamList, |p| {
      loop {
        match p.nth(0) {
          Some(K::Ident) => p.param()?,
          Some(K::RParen) => {
            p.bump();
            return Ok(());
          },
          _ => return p.fail(set(&[K::RParen, K::Ident])),
        }
      }
    });
    Ok(())
  }

  fn param(&mut self) -> PResult {
    self.start(K::Param);
    self.bump();
    self.type_ann()?;
    self.finish();
    Ok(())
  }

  fn defun_body(&mut self) -> PResult {
    self.def_header()?;
    self.doc_or_model()?;
    self.block()
  }

  fn defcap_body(&mut self) -> PResult {
    self.def_header()?;
    self.doc_or_model()?;
    self.cap_meta()?;
    self.block()
  }

  fn defpact_body(&mut self) -> PResult {
    self.def_header()?;
    self.doc_or_model()?;
    if !self.at(K::LParen) {
      return self.fail(set(&[K::LParen]));
    }
    while self.at(K::LParen) {
      match self.nth(1) {
        Some(K::StepKw) => self.paren(K::Step, |p| {
          p.bump();
          p.expr()?;
          if p.at_any(EXPR_START) {
            p.expr()?;
          }
          p.step_end()
        }),
        Some(K::StepWithRollbackKw) => self.paren(K::StepWithRollback, |p| {
          p.bump();
          p.expr()?;
          p.expr()?;
          if p.at_any(EXPR_START) {
            p.expr()?;
          }
          p.step_end()
        }),
        _ => self.paren(K::Error, |p| p.fail(STEP)),
      }
    }
    Ok(())
  }

  fn step_end(&mut self) -> PResult {
    if self.at(K::ModelAnn) {
      self.model_ann()?;
    }
    self.expect_one(K::RParen)
  }

  fn defconst_body(&mut self) -> PResult {
    self.bump();
    self.expect_one(K::Ident)?;
    self.type_ann()?;
    self.expr()?;
    self.doc()
  }

  fn defschema_body(&mut self) -> PResult {
    self.bump();
    self.expect_one(K::Ident)?;
    self.doc_or_model()?;
    while self.at(K::Ident) {
      self.param()?;
    }
    Ok(())
  }

  fn deftable_body(&mut self) -> PResult {
    self.bump();
    self.expect_one(K::Ident)?;
    self.expect_one(K::Colon)?;
    self.expect_one(K::LBrace)?;
    self.parsed_name(K::Name)?;
    self.expect_one(K::RBrace)?;
    self.doc()
  }

  fn defcircuit_body(&mut self) -> PResult {
    self.bump();
    self.expect_one(K::Ident)?;
    self.type_ann()?;
    if !self.at(K::LParen) {
      return self.fail(set(&[K::LParen]));
    }
    self.paren(K::ParamList, |p| {
      loop {
        match p.nth(0) {
          Some(K::Ident) => p.param()?,
          Some(K::LParen) if p.nth(1) == Some(K::Ident) && p.nth_text(1) == Some("witness") => {
            p.paren(K::WitnessParamGroup, |p| {
              p.bump();
              loop {
                match p.nth(0) {
                  Some(K::Ident) => p.param()?,
                  Some(K::RParen) => {
                    p.bump();
                    return Ok(());
                  },
                  _ => return p.fail(set(&[K::RParen, K::Ident])),
                }
              }
            });
          },
          Some(K::RParen) => {
            p.bump();
            return Ok(());
          },
          _ => return p.fail(set(&[K::RParen, K::Ident])),
        }
      }
    });
    self.doc_or_model()?;
    self.block()
  }

  fn definit_body(&mut self) -> PResult {
    self.bump();
    self.type_ann()?;
    if !self.at(K::LParen) {
      return self.fail(set(&[K::LParen]));
    }
    self.paren(K::ParamList, |p| {
      loop {
        match p.nth(0) {
          Some(K::Ident) => p.param()?,
          Some(K::RParen) => {
            p.bump();
            return Ok(());
          },
          _ => return p.fail(set(&[K::RParen, K::Ident])),
        }
      }
    });
    self.doc_or_model()?;
    self.block()
  }

  fn defledger_body(&mut self) -> PResult {
    self.bump();
    self.expect_one(K::Ident)?;
    if !self.at(K::Colon) {
      return self.fail(set(&[K::Colon]));
    }
    self.type_ann()?;
    self.doc_or_model()
  }

  fn defenum_body(&mut self) -> PResult {
    self.bump();
    self.expect_one(K::Ident)?;
    self.doc_or_model()?;
    self.expect_one(K::Ident)?;
    while self.at(K::Ident) {
      self.bump();
    }
    Ok(())
  }

  fn cap_meta(&mut self) -> PResult {
    match self.nth(0) {
      Some(K::ManagedAnn) => {
        self.start(K::Managed);
        self.bump();
        // happy shifts here instead of ending the annotation, so a
        // parameter name commits to `@managed param manager-fn`.
        if self.at(K::Ident) {
          self.bump();
          self.parsed_name(K::Name)?;
        }
        self.finish();
      },
      Some(K::EventAnn) => self.token_node(K::Event),
      _ => {},
    }
    Ok(())
  }

  fn block(&mut self) -> PResult {
    self.expr()?;
    while self.at_any(EXPR_START) {
      self.expr()?;
    }
    Ok(())
  }

  // Annotations.

  /// A string here is always a docstring, even where it could have been
  /// the body: happy resolves that conflict by shifting.
  fn doc_or_model(&mut self) -> PResult {
    match self.nth(0) {
      Some(K::DocAnn) => {
        self.doc_ann()?;
        if self.at(K::ModelAnn) {
          self.model_ann()?;
        }
      },
      Some(K::ModelAnn) => {
        self.model_ann()?;
        if self.at(K::DocAnn) {
          self.doc_ann()?;
        }
      },
      Some(K::String) => self.token_node(K::DocString),
      _ => {},
    }
    Ok(())
  }

  fn doc(&mut self) -> PResult {
    match self.nth(0) {
      Some(K::DocAnn) => self.doc_ann(),
      Some(K::String) => {
        self.token_node(K::DocString);
        Ok(())
      },
      _ => Ok(()),
    }
  }

  fn doc_ann(&mut self) -> PResult {
    self.start(K::DocAnnotation);
    self.bump();
    self.expect_one(K::String)?;
    self.finish();
    Ok(())
  }

  fn model_ann(&mut self) -> PResult {
    self.start(K::ModelAnnotation);
    self.bump();
    self.expect_one(K::LBracket)?;
    while self.at_any(PROP_START) {
      self.prop()?;
    }
    self.expect_one(K::RBracket)?;
    self.finish();
    Ok(())
  }

  fn prop(&mut self) -> PResult {
    crate::stack::grow(|| self.prop_inner())
  }

  fn prop_inner(&mut self) -> PResult {
    match self.nth(0) {
      Some(K::LParen) => {
        self.start(K::PropSeq);
        self.bump();
        while self.at_any(PROP_START) {
          self.prop()?;
        }
        self.expect(K::RParen, PROP_IN_PARENS)?;
        self.finish();
      },
      Some(K::LBracket) => {
        self.start(K::PropList);
        self.bump();
        while self.at_any(PROP_START) {
          self.prop()?;
        }
        self.expect(K::RBracket, PROP_IN_BRACKETS)?;
        self.finish();
      },
      Some(K::Ident) => {
        self.start(K::PropAtom);
        self.bump();
        self.name_tail(true)?;
        self.finish();
      },
      Some(K::Number) => {
        self.start(K::PropAtom);
        self.number_tail()?;
        self.finish();
      },
      _ => self.token_node(K::PropAtom),
    }
    Ok(())
  }

  // Types.

  fn type_ann(&mut self) -> PResult {
    if self.at(K::Colon) {
      self.start(K::TypeAnn);
      self.bump();
      self.ty()?;
      self.finish();
    }
    Ok(())
  }

  fn ty(&mut self) -> PResult {
    crate::stack::grow(|| self.ty_inner())
  }

  fn ty_inner(&mut self) -> PResult {
    match self.nth(0) {
      Some(K::LParen) if self.options.extended_types => {
        self.start(K::TypeApp);
        self.bump();
        let head = self.token_index();
        self.expect_one(K::Ident)?;
        if !EXT_TYPE_CTORS.contains(&self.text(head)) {
          self.error(SyntaxErrorKind::InvalidBaseType, ErrorAt::Token(head));
        }
        loop {
          match self.nth(0) {
            Some(K::RParen) => {
              self.bump();
              break;
            },
            Some(K::Number) => {
              self.start(K::Integer);
              self.bump();
              self.finish();
            },
            Some(k) if TYPE_START.contains(k) || k == K::LParen => {
              self.ty()?;
            },
            _ => return self.fail(set(&[K::RParen])),
          }
        }
      },
      Some(K::LBracket) => {
        self.start(K::TypeList);
        self.bump();
        self.ty()?;
        self.expect_one(K::RBracket)?;
      },
      Some(K::ModuleKw) => {
        self.start(K::TypeModRef);
        self.bump();
        self.expect_one(K::LBrace)?;
        self.module_ref()?;
        loop {
          match self.nth(0) {
            Some(K::Comma) => {
              self.bump();
              self.module_ref()?;
            },
            Some(K::RBrace) => {
              self.bump();
              break;
            },
            _ => return self.fail(set(&[K::RBrace, K::Comma])),
          }
        }
      },
      Some(K::Ident) => {
        let name = self.token_index();
        if self.nth(1) == Some(K::LBrace) {
          self.start(K::TypeObject);
          self.bump();
          self.bump();
          self.start(K::Name);
          self.expect_one(K::Ident)?;
          self.name_tail(false)?;
          self.finish();
          self.expect_one(K::RBrace)?;
          if !matches!(self.text(name), "object" | "table") {
            self.error(SyntaxErrorKind::InvalidBaseType, ErrorAt::Token(name));
          }
        } else {
          self.start(K::TypeName);
          self.bump();
          if !self.options.extended_types && !self.options.syntax_sugars && !PRIM_TYPES.contains(&self.text(name)) {
            self.error(SyntaxErrorKind::InvalidBaseType, ErrorAt::Token(name));
          }
        }
      },
      _ => return self.fail(TYPE_START),
    }
    self.finish();
    Ok(())
  }

  // Expressions.

  fn expr(&mut self) -> PResult {
    crate::stack::grow(|| self.expr_inner())
  }

  fn expr_inner(&mut self) -> PResult {
    match self.nth(0) {
      Some(K::LParen) => self.paren_expr(PAREN_EXPR),
      Some(K::LBracket) => return self.list(),
      Some(K::LBrace) => return self.brace(false),
      Some(K::Ident) => {
        self.start(K::Var);
        self.bump();
        self.name_tail(true)?;
        self.finish();
      },
      Some(K::Number) => {
        let kind = if self.nth(1) == Some(K::Dot) {
          K::Decimal
        } else {
          K::Integer
        };
        self.start(kind);
        self.number_tail()?;
        self.finish();
      },
      Some(K::String | K::Tick) => self.token_node(K::StringLit),
      Some(K::True | K::False) => self.token_node(K::Bool),
      _ => return self.fail(EXPR_START),
    }
    Ok(())
  }

  /// `NUM` or `NUM . NUM`, whitespace allowed between the three tokens.
  fn number_tail(&mut self) -> PResult {
    let whole = self.token_index();
    self.bump();
    if self.at(K::Dot) {
      self.bump();
      let frac = self.token_index();
      self.expect_one(K::Number)?;
      let places = self.text(frac).chars().count();
      if places > 255 {
        self.error(
          SyntaxErrorKind::PrecisionOverflow(to_u32(places)),
          ErrorAt::Token(whole),
        );
      }
    }
    Ok(())
  }

  fn paren_expr(&mut self, expected: TokenSet) {
    match self.nth(1) {
      Some(K::RParen) => {
        self.start(K::Unit);
        self.bump();
        self.bump();
        self.finish();
      },
      Some(K::Let | K::LetStar) => self.paren(K::LetExpr, Self::let_body),
      Some(K::Lambda) => self.paren(K::LambdaExpr, Self::lambda_body),
      Some(K::Ident) if self.options.syntax_sugars && self.nth_text(1) == Some("match") => {
        self.paren(K::MatchExpr, Self::match_body);
      },
      Some(k) if EXPR_START.contains(k) => self.paren(K::App, Self::app_body),
      _ => self.paren(K::Error, |p| p.fail(expected)),
    }
  }

  fn match_body(&mut self) -> PResult {
    self.bump();
    self.expr()?;
    if !self.at(K::LParen) {
      return self.fail(set(&[K::LParen]));
    }
    while self.at(K::LParen) {
      self.paren(K::MatchArm, Self::match_arm_body);
    }
    self.expect_one(K::RParen)
  }

  fn match_arm_body(&mut self) -> PResult {
    self.expr()?;
    self.block()?;
    self.expect_one(K::RParen)
  }

  fn app_body(&mut self) -> PResult {
    self.expr()?;
    loop {
      match self.nth(0) {
        Some(K::LBrace) => self.brace(true)?,
        Some(k) if EXPR_START.contains(k) => self.expr()?,
        _ => break,
      }
    }
    self.expect_one(K::RParen)
  }

  fn let_body(&mut self) -> PResult {
    self.bump();
    if !self.at(K::LParen) {
      return self.fail(set(&[K::LParen]));
    }
    self.paren(K::BinderList, |p| {
      if !p.at(K::LParen) {
        return p.fail(set(&[K::LParen]));
      }
      loop {
        p.paren(K::Binder, |p| {
          p.start(K::Param);
          p.expect_one(K::Ident)?;
          p.type_ann()?;
          p.finish();
          p.expr()?;
          p.expect_one(K::RParen)
        });
        if !p.at(K::LParen) {
          return p.expect(K::RParen, set(&[K::LParen, K::RParen]));
        }
      }
    });
    self.block()?;
    self.expect_one(K::RParen)
  }

  fn lambda_body(&mut self) -> PResult {
    self.bump();
    if !self.at(K::LParen) {
      return self.fail(set(&[K::LParen]));
    }
    self.paren(K::ParamList, |p| {
      loop {
        match p.nth(0) {
          Some(K::Ident) => p.param()?,
          Some(K::RParen) => {
            p.bump();
            return Ok(());
          },
          _ => return p.fail(set(&[K::RParen, K::Ident])),
        }
      }
    });
    self.block()?;
    self.expect_one(K::RParen)
  }

  fn list(&mut self) -> PResult {
    self.start(K::List);
    self.bump();
    if self.at_any(EXPR_START) {
      self.expr()?;
      if self.at(K::Comma) {
        while self.at(K::Comma) {
          self.bump();
          self.expr()?;
        }
      } else {
        while self.at_any(EXPR_START) {
          self.expr()?;
        }
      }
    }
    self.expect_one(K::RBracket)?;
    self.finish();
    Ok(())
  }

  /// `{` starts an object, or, among an application's arguments, a binding
  /// form when its first key is followed by `:=`.
  fn brace(&mut self, in_app: bool) -> PResult {
    let keyed = matches!(self.nth(1), Some(K::String | K::Tick));
    if in_app && keyed && self.nth(2) == Some(K::BindAssign) {
      return self.binding();
    }
    self.start(K::Object);
    self.bump();
    if keyed {
      if self.options.syntax_sugars && self.at(K::Tick) && matches!(self.nth(1), Some(K::Comma | K::RBrace)) {
        self.start(K::PunnedField);
        self.bump();
        self.finish();
      } else {
        self.start(K::Field);
        self.bump();
        if in_app && !self.at(K::Colon) {
          return self.fail(set(&[K::Colon, K::BindAssign]));
        }
        self.expect_one(K::Colon)?;
        self.expr()?;
        self.finish();
      }
    }
    while self.at(K::Comma) {
      self.bump();
      if !self.at_any(STRING_KEY) {
        return self.fail(STRING_KEY);
      }
      if self.options.syntax_sugars && self.at(K::Tick) && matches!(self.nth(1), Some(K::Comma | K::RBrace)) {
        self.start(K::PunnedField);
        self.bump();
        self.finish();
      } else {
        self.start(K::Field);
        self.bump();
        self.expect_one(K::Colon)?;
        self.expr()?;
        self.finish();
      }
    }
    self.expect_one(K::RBrace)?;
    self.finish();
    Ok(())
  }

  fn binding(&mut self) -> PResult {
    self.start(K::Binding);
    self.bump();
    self.bind_pair()?;
    loop {
      match self.nth(0) {
        Some(K::Comma) => {
          self.bump();
          if !self.at_any(STRING_KEY) {
            return self.fail(STRING_KEY);
          }
          self.bind_pair()?;
        },
        Some(K::RBrace) => {
          self.bump();
          break;
        },
        _ => return self.fail(set(&[K::RBrace, K::Comma])),
      }
    }
    self.finish();
    Ok(())
  }

  fn bind_pair(&mut self) -> PResult {
    self.start(K::BindPair);
    self.bump();
    self.expect_one(K::BindAssign)?;
    self.start(K::Param);
    self.expect_one(K::Ident)?;
    self.type_ann()?;
    self.finish();
    self.finish();
    Ok(())
  }
}

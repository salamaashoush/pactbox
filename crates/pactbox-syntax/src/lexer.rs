//! The lexer.
//!
//! The reference lexer (alex, `%encoding "latin1"`) classifies each character
//! by the low eight bits of its code point, so U+0141 is a letter, U+0120 is
//! whitespace and U+010A ends a comment. Classifying by that byte is both
//! the fast path and the reference behaviour. Token text keeps the original
//! characters; string bodies are scanned by real character.
//!
//! Matching is longest-match with ties broken by rule order: comment,
//! whitespace, keywords, integer, single-tick symbol, punctuation, string,
//! identifier.

use crate::chars::is_space;
use crate::kind::SyntaxKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StringError {
  Unterminated,
  Newline,
  CarriageReturn,
  InvalidMultiline,
  CarriageReturnEscape,
  InvalidEscape,
}

impl StringError {
  #[must_use]
  pub fn message(self) -> &'static str {
    match self {
      Self::Unterminated => "did not close string literal",
      Self::Newline => "newline in string literal",
      Self::CarriageReturn => "carriage return in string literal",
      Self::InvalidMultiline => "Invalid multiline string",
      Self::CarriageReturnEscape => "carriage return is not supported in strings literals",
      Self::InvalidEscape => "Invalid escape sequence",
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LexErrorKind {
  /// No rule matches: `found` is where the automaton got stuck and `last`
  /// the character before it (`'\0'` at the start of input).
  UnexpectedChar {
    found: char,
    last: char,
  },
  OutOfInput {
    last: char,
  },
  String(StringError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LexError {
  pub kind: LexErrorKind,
  /// Byte offset of the position the reference reports.
  pub at: u32,
  /// The offending token.
  pub token: u32,
}

/// Tokens as parallel arrays. `starts` has one extra entry, the input
/// length, so token `i` spans `starts[i]..starts[i + 1]`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
  pub kinds: Vec<SyntaxKind>,
  pub starts: Vec<u32>,
}

impl Tokens {
  #[must_use]
  pub fn len(&self) -> usize {
    self.kinds.len()
  }

  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.kinds.is_empty()
  }

  #[must_use]
  pub fn range(&self, i: usize) -> std::ops::Range<usize> {
    self.starts[i] as usize..self.starts[i + 1] as usize
  }

  #[must_use]
  pub fn text<'s>(&self, src: &'s str, i: usize) -> &'s str {
    &src[self.range(i)]
  }
}

const ALPHA: u8 = 1;
const DIGIT: u8 = 2;
const PSYM: u8 = 4;
const WHITE: u8 = 8;

fn class(b: u8) -> u8 {
  match b {
    b'a'..=b'z' | b'A'..=b'Z' => ALPHA,
    b'0'..=b'9' => DIGIT,
    b'%' | b'#' | b'+' | b'-' | b'_' | b'&' | b'$' | b'@' | b'<' | b'>' | b'=' | b'^' | b'?' | b'*' | b'!' | b'|'
    | b'/' | b'~' => PSYM,
    b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r' => WHITE,
    _ => 0,
  }
}

fn keyword(word: &[u8]) -> Option<SyntaxKind> {
  use SyntaxKind as K;
  Some(match word {
    b"let*" => K::LetStar,
    b"let" => K::Let,
    b"defun" => K::DefunKw,
    b"defcap" => K::DefcapKw,
    b"defconst" => K::DefconstKw,
    b"defschema" => K::DefschemaKw,
    b"deftable" => K::DeftableKw,
    b"defpact" => K::DefpactKw,
    b"interface" => K::InterfaceKw,
    b"module" => K::ModuleKw,
    b"bless" => K::BlessKw,
    b"implements" => K::ImplementsKw,
    b"use" => K::UseKw,
    b"true" => K::True,
    b"false" => K::False,
    b"lambda" => K::Lambda,
    b"@doc" => K::DocAnn,
    b"@model" => K::ModelAnn,
    b"@event" => K::EventAnn,
    b"@managed" => K::ManagedAnn,
    b"step-with-rollback" => K::StepWithRollbackKw,
    b"step" => K::StepKw,
    _ => return None,
  })
}

struct Lexer<'a> {
  src: &'a str,
  bytes: &'a [u8],
  pos: usize,
  tokens: Tokens,
  errors: Vec<LexError>,
}

/// Lexes the whole input. Errors never stop the lexer: the offending text
/// becomes a [`SyntaxKind::LexError`] token (or a string token, for a bad
/// string) so the tokens always cover the input exactly.
#[must_use]
pub fn lex(src: &str) -> (Tokens, Vec<LexError>) {
  let mut lx = Lexer {
    src,
    bytes: src.as_bytes(),
    pos: 0,
    tokens: Tokens::default(),
    errors: Vec::new(),
  };
  lx.tokens.kinds.reserve(src.len() / 3);
  lx.tokens.starts.reserve(src.len() / 3 + 1);
  while lx.pos < lx.bytes.len() {
    lx.token();
  }
  lx.tokens.starts.push(offset(src.len()));
  (lx.tokens, lx.errors)
}

fn offset(i: usize) -> u32 {
  u32::try_from(i).unwrap_or(u32::MAX)
}

impl Lexer<'_> {
  /// The low byte of the character at `i` and the character's UTF-8 length.
  fn peek_at(&self, i: usize) -> Option<(u8, usize)> {
    let b = *self.bytes.get(i)?;
    if b < 0x80 {
      return Some((b, 1));
    }
    let c = self.src[i..].chars().next()?;
    Some(((u32::from(c) & 0xFF) as u8, c.len_utf8()))
  }

  fn peek(&self) -> Option<u8> {
    self.peek_at(self.pos).map(|(b, _)| b)
  }

  fn bump(&mut self) {
    if let Some((_, n)) = self.peek_at(self.pos) {
      self.pos += n;
    }
  }

  /// Advances over characters whose low byte satisfies `pred` and returns
  /// how many characters it passed.
  fn eat_while(&mut self, pred: impl Fn(u8) -> bool) -> usize {
    let mut n = 0;
    while let Some((b, len)) = self.peek_at(self.pos) {
      if !pred(b) {
        break;
      }
      self.pos += len;
      n += 1;
    }
    n
  }

  fn push(&mut self, kind: SyntaxKind, start: usize) {
    self.tokens.kinds.push(kind);
    self.tokens.starts.push(offset(start));
  }

  fn token(&mut self) {
    use SyntaxKind as K;
    let start = self.pos;
    let Some(b) = self.peek() else { return };
    let kind = match b {
      b';' => {
        self.bump();
        self.eat_while(|b| b != b'\n');
        self.bump();
        K::Comment
      },
      b'"' => {
        self.bump();
        self.string();
        K::String
      },
      b'\'' => {
        self.bump();
        if self.peek().is_some_and(|b| class(b) & ALPHA != 0) {
          self.eat_while(|b| class(b) & (ALPHA | DIGIT) != 0 || b == b'-' || b == b'_');
          K::Tick
        } else {
          return self.unexpected(start);
        }
      },
      b'(' => self.single(K::LParen),
      b')' => self.single(K::RParen),
      b'{' => self.single(K::LBrace),
      b'}' => self.single(K::RBrace),
      b'[' => self.single(K::LBracket),
      b']' => self.single(K::RBracket),
      b',' => self.single(K::Comma),
      b'.' => self.single(K::Dot),
      b':' => {
        self.bump();
        match self.peek() {
          Some(b'=') => self.single(K::BindAssign),
          Some(b':') => self.single(K::DynAcc),
          _ => K::Colon,
        }
      },
      _ => match class(b) {
        WHITE => {
          self.eat_while(|b| class(b) == WHITE);
          K::Whitespace
        },
        DIGIT => {
          self.eat_while(|b| class(b) == DIGIT);
          K::Number
        },
        ALPHA | PSYM => self.ident_like(start),
        _ => return self.unexpected(start),
      },
    };
    self.push(kind, start);
  }

  fn single(&mut self, kind: SyntaxKind) -> SyntaxKind {
    self.bump();
    kind
  }

  /// Identifiers, keywords and negative integers compete for the longest
  /// match; an integer wins a tie with an identifier, a keyword wins a tie
  /// with both.
  fn ident_like(&mut self, start: usize) -> SyntaxKind {
    let negative_digits = if let Some((b'-', sign)) = self.peek_at(self.pos) {
      let mut i = self.pos + sign;
      let mut n = 0;
      while let Some((b, len)) = self.peek_at(i) {
        if class(b) != DIGIT {
          break;
        }
        i += len;
        n += 1;
      }
      n
    } else {
      0
    };
    let len = self.eat_while(|b| class(b) != 0 && class(b) != WHITE);
    if negative_digits > 0 && len == negative_digits + 1 {
      return SyntaxKind::Number;
    }
    let word = &self.bytes[start..self.pos];
    if word.is_ascii() {
      keyword(word)
    } else {
      let low: Vec<u8> = self.src[start..self.pos]
        .chars()
        .map(|c| (u32::from(c) & 0xFF) as u8)
        .collect();
      keyword(&low)
    }
    .unwrap_or(SyntaxKind::Ident)
  }

  /// No rule matched. The reference names the character where its automaton
  /// got stuck and the one before it; the token also takes the stuck
  /// character so lexing always advances.
  fn unexpected(&mut self, start: usize) {
    let stuck = self.pos;
    let last = self.src[..stuck].chars().next_back().unwrap_or('\0');
    let kind = match self.src[stuck..].chars().next() {
      Some(found) => {
        self.pos += found.len_utf8();
        LexErrorKind::UnexpectedChar { found, last }
      },
      None => LexErrorKind::OutOfInput { last },
    };
    let token = offset(self.tokens.len());
    self.errors.push(LexError {
      kind,
      at: offset(start),
      token,
    });
    self.push(SyntaxKind::LexError, start);
  }

  /// Scans a string body after its opening quote. The reference reports
  /// every string error just after the opening quote, because its scanner
  /// only commits input once the literal closes.
  fn string(&mut self) {
    let after_quote = self.pos;
    let mut error = None;
    loop {
      let Some(c) = self.src[self.pos..].chars().next() else {
        error.get_or_insert(StringError::Unterminated);
        break;
      };
      match c {
        '"' => {
          self.pos += 1;
          break;
        },
        '\n' => {
          error.get_or_insert(StringError::Newline);
          break;
        },
        '\r' => {
          error.get_or_insert(StringError::CarriageReturn);
          self.pos += 1;
        },
        '\\' => {
          self.pos += 1;
          if let Err(e) = self.escape() {
            error.get_or_insert(e);
          }
        },
        c => self.pos += c.len_utf8(),
      }
    }
    if let Some(e) = error {
      let token = offset(self.tokens.len());
      self.errors.push(LexError {
        kind: LexErrorKind::String(e),
        at: offset(after_quote),
        token,
      });
    }
  }

  fn escape(&mut self) -> Result<(), StringError> {
    let Some(c) = self.src[self.pos..].chars().next() else {
      return Err(StringError::Unterminated);
    };
    if is_space(c) {
      return self.multiline_gap();
    }
    match c {
      'n' | 't' | '\\' | '"' | '\'' => {
        self.pos += 1;
        Ok(())
      },
      'r' => {
        self.pos += 1;
        Err(StringError::CarriageReturnEscape)
      },
      _ => Err(StringError::InvalidEscape),
    }
  }

  /// `\<whitespace...>\` continues a string across lines.
  fn multiline_gap(&mut self) -> Result<(), StringError> {
    while let Some(c) = self.src[self.pos..].chars().next() {
      if is_space(c) {
        self.pos += c.len_utf8();
      } else if c == '\\' {
        self.pos += 1;
        return Ok(());
      } else {
        return Err(StringError::InvalidMultiline);
      }
    }
    Err(StringError::Unterminated)
  }
}

/// The literal [`string_value`] decodes back to `value`, quotes included.
/// `None` when `value` holds a carriage return, which a Pact string
/// literal cannot spell: raw, it ends the literal, and `\r` is refused.
#[must_use]
pub fn quote_string(value: &str) -> Option<String> {
  let mut out = String::with_capacity(value.len().saturating_add(2));
  out.push('"');
  for c in value.chars() {
    match c {
      '\\' => out.push_str("\\\\"),
      '"' => out.push_str("\\\""),
      '\n' => out.push_str("\\n"),
      '\t' => out.push_str("\\t"),
      '\r' => return None,
      c => out.push(c),
    }
  }
  out.push('"');
  Some(out)
}

/// Decodes a well-formed string literal, quotes included; `None` for one
/// the lexer reported. The opener is any character whose low byte is `"`,
/// the closer is `"` itself.
#[must_use]
pub fn string_value(literal: &str) -> Option<String> {
  let mut opener = literal.chars();
  opener.next()?;
  let body = opener.as_str().strip_suffix('"')?;
  let mut out = String::with_capacity(body.len());
  let mut chars = body.chars();
  while let Some(c) = chars.next() {
    if c != '\\' {
      out.push(c);
      continue;
    }
    match chars.next()? {
      'n' => out.push('\n'),
      't' => out.push('\t'),
      '\\' => out.push('\\'),
      '"' => out.push('"'),
      '\'' => out.push('\''),
      c if is_space(c) => loop {
        match chars.next()? {
          c if is_space(c) => {},
          '\\' => break,
          _ => return None,
        }
      },
      _ => return None,
    }
  }
  Some(out)
}

use std::fmt::Write;

use crate::kind::{SyntaxKind, TokenSet};
use crate::lexer::{LexErrorKind, Tokens, string_value};
use crate::line_index::{LineCol, LineIndex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntaxErrorKind {
  Lex(LexErrorKind),
  /// The parser needed one of these tokens.
  Expected(TokenSet),
  /// Input continues after a complete program and starts with `)`.
  TooManyCloseParens,
  /// Input continues after a complete program.
  UnexpectedInput,
  /// A module declares no definitions, only `use`, `implements` or `bless`.
  NoDefinitions,
  /// A decimal literal with more than 255 places.
  PrecisionOverflow(u32),
  /// A type name that is not a type.
  InvalidBaseType,
}

/// Where an error sits, which decides both the reported position and, for
/// the remaining-input errors, which tokens the message lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorAt {
  /// The significant token at this index.
  Token(u32),
  /// The end of input. The reference reports position 0:0 here.
  Eof,
  /// A byte offset, for lexer errors.
  Offset(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyntaxError {
  pub kind: SyntaxErrorKind,
  pub at: ErrorAt,
}

impl SyntaxError {
  /// The byte offset the reference reports, `None` meaning 0:0.
  #[must_use]
  pub fn offset(&self, tokens: &Tokens) -> Option<u32> {
    match self.at {
      ErrorAt::Token(t) => Some(tokens.starts[t as usize]),
      ErrorAt::Offset(o) => Some(o),
      ErrorAt::Eof => None,
    }
  }

  /// The position the reference reports.
  #[must_use]
  pub fn position(&self, src: &str, tokens: &Tokens, index: &LineIndex) -> LineCol {
    self
      .offset(tokens)
      .map_or_else(LineCol::default, |o| index.line_col(src, o))
  }

  /// The reference's on-chain message, before its 256-character bound.
  #[must_use]
  pub fn message(&self, src: &str, tokens: &Tokens) -> String {
    match self.kind {
      SyntaxErrorKind::Lex(LexErrorKind::UnexpectedChar { found, last }) => {
        format!("Encountered an unexpected character \"{found}\". Last seen \"{last}\"")
      },
      SyntaxErrorKind::Lex(LexErrorKind::OutOfInput { last }) => {
        format!("Ran out of input before finding a lexeme. Last character seen:  \"{last}\"")
      },
      SyntaxErrorKind::Lex(LexErrorKind::String(e)) => format!("String literal parsing error:  {}", e.message()),
      SyntaxErrorKind::Expected(set) => format!(
        "ParseError: Expected: {}",
        render_list(set.iter().map(SyntaxKind::grammar_name))
      ),
      SyntaxErrorKind::NoDefinitions => {
        "ParseError: Expected: at least one of [defun, defcap, defschema, deftable, defpact, defconst]".to_owned()
      },
      SyntaxErrorKind::TooManyCloseParens => {
        format!(
          "ParseError: Too many closing parentheses. Remaining tokens: {}",
          self.remaining(src, tokens, 1)
        )
      },
      SyntaxErrorKind::UnexpectedInput => {
        format!(
          "ParseError: Unexpected input after expression. Remaining tokens: {}",
          self.remaining(src, tokens, 0)
        )
      },
      SyntaxErrorKind::PrecisionOverflow(n) => {
        format!("ParseError: Precision overflow (>=255 decimal places):  {n} decimals")
      },
      SyntaxErrorKind::InvalidBaseType => format!("ParseError: No such type: {}", self.token_text(src, tokens)),
    }
  }

  /// The reference REPL's wording, which differs from the on-chain text.
  #[must_use]
  pub fn repl_message(&self, src: &str, tokens: &Tokens) -> String {
    match self.kind {
      SyntaxErrorKind::Lex(LexErrorKind::UnexpectedChar { found, last }) => {
        format!("Lexical Error: Encountered unexpected character \"{found}\", Last seen \"{last}\"")
      },
      SyntaxErrorKind::Lex(LexErrorKind::OutOfInput { last }) => {
        format!("Lexical Error: Ran out of input before finding a lexeme. Last Character seen:  ({last})")
      },
      SyntaxErrorKind::Lex(LexErrorKind::String(e)) => {
        format!("Lexical Error: String literal parsing error:  {}", e.message())
      },
      SyntaxErrorKind::Expected(set) => format!("Expected: {}", render_list(set.iter().map(SyntaxKind::grammar_name))),
      SyntaxErrorKind::NoDefinitions => {
        "Expected: at least one of [defun, defcap, defschema, deftable, defpact, defconst]".to_owned()
      },
      SyntaxErrorKind::TooManyCloseParens => {
        format!(
          "Too many closing parens, remaining tokens: {}",
          self.remaining(src, tokens, 1)
        )
      },
      SyntaxErrorKind::UnexpectedInput => {
        format!(
          "Unexpected input after expr, remaining tokens: {}",
          self.remaining(src, tokens, 0)
        )
      },
      SyntaxErrorKind::PrecisionOverflow(n) => format!("Precision overflow (>=255 decimal places):  {n} decimals"),
      SyntaxErrorKind::InvalidBaseType => format!("No such type: {}", self.token_text(src, tokens)),
    }
  }

  /// The text of the token the error sits on.
  #[must_use]
  pub fn token_text<'s>(&self, src: &'s str, tokens: &Tokens) -> &'s str {
    match self.at {
      ErrorAt::Token(t) => tokens.text(src, t as usize),
      _ => "",
    }
  }

  /// The reference's rendering of the significant tokens from the error
  /// on, skipping `skip` of them.
  #[must_use]
  pub fn remaining(&self, src: &str, tokens: &Tokens, skip: usize) -> String {
    let ErrorAt::Token(first) = self.at else {
      return "[]".to_owned();
    };
    let rest = (first as usize..tokens.len())
      .filter(|&i| !tokens.kinds[i].is_trivia())
      .skip(skip);
    render_list(rest.map(|i| render_token(src, tokens, i)))
  }
}

/// `renderTokenText`.
fn render_token(src: &str, tokens: &Tokens, i: usize) -> String {
  let text = tokens.text(src, i);
  match tokens.kinds[i] {
    SyntaxKind::Ident => format!("ident<{text}>"),
    SyntaxKind::Number => format!("number<{text}>"),
    // The token keeps its quote and the reference adds another.
    SyntaxKind::Tick => format!("'{text}"),
    SyntaxKind::String => format!("\"{}\"", string_value(text).unwrap_or_default()),
    kind => kind.canonical_text().to_owned(),
  }
}

/// `renderRemaining`: at most ten items, then an ellipsis.
fn render_list<S: AsRef<str>>(items: impl Iterator<Item = S>) -> String {
  let mut out = String::from("[");
  for (n, item) in items.enumerate() {
    if n > 0 {
      out.push_str(", ");
    }
    if n == 10 {
      out.push_str("...");
      break;
    }
    let _ = write!(out, "{}", item.as_ref());
  }
  out.push(']');
  out
}

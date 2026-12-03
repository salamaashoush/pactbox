//! Human-friendly LSP syntax diagnostics: pinpoints unclosed and mismatched
//! delimiters back to their opening line, links the offending token via
//! `relatedInformation`, suppresses cascading duplicate errors, and replaces
//! raw parser-generator token lists with plain prose.

use std::collections::BTreeSet;

use kda_pact_syntax::{ErrorAt, LexErrorKind, SyntaxError, SyntaxErrorKind, SyntaxKind as K, TokenSet};
use lsp_types::{Diagnostic, DiagnosticRelatedInformation, DiagnosticSeverity, Location, NumberOrString, Uri};

use crate::diagnostics::{SOURCE, code};
use crate::lines::to_u32;
use crate::model::FileModel;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Delim {
  Paren,
  Bracket,
  Brace,
}

impl Delim {
  pub(crate) fn open_char(self) -> char {
    match self {
      Self::Paren => '(',
      Self::Bracket => '[',
      Self::Brace => '{',
    }
  }

  pub(crate) fn close_char(self) -> char {
    match self {
      Self::Paren => ')',
      Self::Bracket => ']',
      Self::Brace => '}',
    }
  }

  fn from_open(kind: K) -> Option<Self> {
    match kind {
      K::LParen => Some(Self::Paren),
      K::LBracket => Some(Self::Bracket),
      K::LBrace => Some(Self::Brace),
      _ => None,
    }
  }

  pub(crate) fn from_close(kind: K) -> Option<Self> {
    match kind {
      K::RParen => Some(Self::Paren),
      K::RBracket => Some(Self::Bracket),
      K::RBrace => Some(Self::Brace),
      _ => None,
    }
  }
}

#[derive(Clone, Copy, Debug)]
struct OpenDelim {
  delim: Delim,
  tok_idx: usize,
  start: u32,
  end: u32,
  head: Option<K>,
  line: u32,
}

/// Converts every syntax error in `model.parse` into pinpoint, human-readable
/// LSP diagnostics.
pub(crate) fn diagnostics(model: &FileModel, uri: &Uri) -> Vec<Diagnostic> {
  if model.parse.errors.is_empty() {
    return Vec::new();
  }
  let mut out = Vec::new();
  let mut reported_openers: BTreeSet<usize> = BTreeSet::new();
  let mut reported_spans: BTreeSet<(u32, u32)> = BTreeSet::new();

  for &err in &model.parse.errors {
    if let Some(diag) = diagnose_one(model, uri, err, &mut reported_openers, &mut reported_spans) {
      out.push(diag);
    }
  }
  out
}

fn diagnose_one(
  model: &FileModel,
  uri: &Uri,
  err: SyntaxError,
  reported_openers: &mut BTreeSet<usize>,
  reported_spans: &mut BTreeSet<(u32, u32)>,
) -> Option<Diagnostic> {
  let tokens = &model.parse.tokens;

  if err.at == ErrorAt::Eof {
    let stack = scan_delimiters_until(model, None);
    if let Some(&open) = stack.last() {
      if !reported_openers.insert(open.tok_idx) {
        return None;
      }
      return Some(unclosed_eof_diagnostic(model, uri, &stack, open));
    }
  }

  if let ErrorAt::Token(tok) = err.at {
    let tok_idx = tok as usize;
    let kind = tokens.kinds.get(tok_idx).copied()?;

    if let Some(found_close) = Delim::from_close(kind) {
      let stack = scan_delimiters_until(model, Some(tok_idx));
      if err.kind == SyntaxErrorKind::TooManyCloseParens || stack.is_empty() {
        let span = token_span(model, tok_idx);
        if !reported_spans.insert((span.start, span.end)) {
          return None;
        }
        return Some(make_diag(
          model,
          span,
          code::SYNTAX,
          format!(
            "Unexpected `{}` — no matching `{}`",
            found_close.close_char(),
            found_close.open_char()
          ),
          None,
        ));
      }
      if let Some(&open) = stack.last()
        && open.delim != found_close
      {
        let span = token_span(model, tok_idx);
        if !reported_spans.insert((span.start, span.end)) {
          return None;
        }
        reported_openers.insert(open.tok_idx);
        let related = vec![DiagnosticRelatedInformation {
          location: Location {
            uri: uri.clone(),
            range: model.range(&(open.start..open.end)),
          },
          message: format!(
            "Unclosed `{}` opened here on line {}",
            open.delim.open_char(),
            open.line + 1
          ),
        }];
        return Some(make_diag(
          model,
          span,
          code::MISMATCHED_DELIMITER,
          format!(
            "Mismatched delimiter: expected `{}`, found `{}`",
            open.delim.close_char(),
            found_close.close_char()
          ),
          Some(related),
        ));
      }
    }

    if is_decl_token(model, tok_idx, kind)
      && matches!(err.kind, SyntaxErrorKind::Expected(_))
      && let Some(diag) = check_unclosed_before_keyword(model, uri, tok_idx, kind, reported_openers)
    {
      return Some(diag);
    }
  }

  let span = error_span(model, err.at);
  if !reported_spans.insert((span.start, span.end)) {
    return None;
  }
  Some(make_diag(
    model,
    span,
    code::SYNTAX,
    format_syntax_error(model, err),
    None,
  ))
}

fn unclosed_eof_diagnostic(model: &FileModel, uri: &Uri, stack: &[OpenDelim], open: OpenDelim) -> Diagnostic {
  let message = if stack.len() == 1 {
    format!(
      "Unclosed `{}` — missing `{}`",
      open.delim.open_char(),
      open.delim.close_char()
    )
  } else {
    format!(
      "Unclosed `{}` — missing `{}` ({} unclosed delimiters)",
      open.delim.open_char(),
      open.delim.close_char(),
      stack.len()
    )
  };
  let eof = last_non_trivia_end(model);
  let related = vec![DiagnosticRelatedInformation {
    location: Location {
      uri: uri.clone(),
      range: model.range(&(eof..eof)),
    },
    message: format!(
      "Reached end of file while `{}` on line {} was still open",
      open.delim.open_char(),
      open.line + 1
    ),
  }];
  make_diag(
    model,
    open.start..open.end,
    code::UNCLOSED_DELIMITER,
    message,
    Some(related),
  )
}

fn check_unclosed_before_keyword(
  model: &FileModel,
  uri: &Uri,
  tok_idx: usize,
  kw: K,
  reported_openers: &mut BTreeSet<usize>,
) -> Option<Diagnostic> {
  let mut stack = scan_delimiters_until(model, Some(tok_idx));
  // Pop the `(` that directly opens `(use ...)`, `(defun ...)`, etc.
  if let Some(&top) = stack.last()
    && top.delim == Delim::Paren
    && next_non_trivia(model, top.tok_idx + 1) == Some(tok_idx)
  {
    stack.pop();
  }

  let expected_depth = if matches!(kw, K::ModuleKw | K::InterfaceKw) {
    0
  } else {
    stack
      .iter()
      .rposition(|o| o.delim == Delim::Paren && matches!(o.head, Some(K::ModuleKw | K::InterfaceKw)))
      .map_or(0, |i| i + 1)
  };

  if stack.len() <= expected_depth {
    return None;
  }

  let unclosed = &stack[expected_depth..];
  let open = *unclosed.last()?;
  if !reported_openers.insert(open.tok_idx) {
    return None;
  }
  for u in unclosed {
    reported_openers.insert(u.tok_idx);
  }

  let kw_span = token_span(model, tok_idx);
  let kw_line = model.lines.position(&model.text, kw_span.start).line + 1;
  let kw_text = if kw.canonical_text().is_empty() {
    model.parse.tokens.text(&model.text, tok_idx)
  } else {
    kw.canonical_text()
  };
  let closers: String = unclosed.iter().rev().map(|u| u.delim.close_char()).collect();
  let message = format!(
    "Unclosed `{}` — missing `{closers}` before `({kw_text} ...)` on line {kw_line}",
    open.delim.open_char()
  );
  let related = vec![DiagnosticRelatedInformation {
    location: Location {
      uri: uri.clone(),
      range: model.range(&kw_span),
    },
    message: format!(
      "`({kw_text} ...)` encountered here while `{}` on line {} was still open",
      open.delim.open_char(),
      open.line + 1
    ),
  }];
  Some(make_diag(
    model,
    open.start..open.end,
    code::UNCLOSED_DELIMITER,
    message,
    Some(related),
  ))
}

/// Computes the insertion offset and missing closing delimiter(s) for an
/// `unclosed-delimiter` diagnostic pointing at `open_offset`.
pub(crate) fn missing_delimiter_fix(model: &FileModel, open_offset: u32) -> Option<(u32, String)> {
  let tokens = &model.parse.tokens;
  let open_idx = tokens.starts.binary_search(&open_offset).ok()?;
  let open_delim = Delim::from_open(*tokens.kinds.get(open_idx)?)?;
  let open_line = model.lines.position(&model.text, open_offset).line;
  let open_indent = line_indent(&model.text, open_offset);

  // Determine how many delimiters need closing (usually 1, or more when nested
  // unclosed forms precede a sibling declaration keyword).
  let mut closers = String::new();
  closers.push(open_delim.close_char());

  let mut depth: usize = 0;
  let mut last_end = tokens.starts.get(open_idx + 1).copied().unwrap_or(open_offset);
  let mut prev_line = open_line;

  for i in (open_idx + 1)..tokens.len() {
    let kind = tokens.kinds[i];
    if kind.is_trivia() {
      continue;
    }
    let start = tokens.starts[i];
    let end = tokens.starts[i + 1];
    let line = model.lines.position(&model.text, start).line;
    let first_on_line = line > prev_line;

    if depth == 0 && first_on_line {
      let indent = line_indent(&model.text, start);
      let starts_decl =
        kind == K::LParen && next_non_trivia(model, i + 1).is_some_and(|n| is_decl_token(model, n, tokens.kinds[n]));
      if indent <= open_indent || starts_decl {
        if starts_decl {
          let extra = unclosed_count_before_decl(model, i, open_idx);
          for delim in extra {
            closers.push(delim.close_char());
          }
        }
        return Some((last_end, closers));
      }
    }

    if Delim::from_open(kind).is_some() {
      depth += 1;
    } else if Delim::from_close(kind).is_some() {
      if depth == 0 {
        return Some((last_end, closers));
      }
      depth -= 1;
    }

    last_end = end;
    prev_line = line;
  }

  Some((last_end, closers))
}

/// Computes the replacement closer for a `mismatched-delimiter` diagnostic at `close_offset`.
pub(crate) fn expected_closer_at(model: &FileModel, close_offset: u32) -> Option<char> {
  let tokens = &model.parse.tokens;
  let tok_idx = tokens.starts.binary_search(&close_offset).ok()?;
  let stack = scan_delimiters_until(model, Some(tok_idx));
  stack.last().map(|o| o.delim.close_char())
}

fn unclosed_count_before_decl(model: &FileModel, lparen_idx: usize, open_idx: usize) -> Vec<Delim> {
  let Some(kw_idx) = next_non_trivia(model, lparen_idx + 1) else {
    return Vec::new();
  };
  let kw = model.parse.tokens.kinds[kw_idx];
  let stack = scan_delimiters_until(model, Some(lparen_idx));
  let expected_depth = if matches!(kw, K::ModuleKw | K::InterfaceKw) {
    0
  } else {
    stack
      .iter()
      .rposition(|o| o.delim == Delim::Paren && matches!(o.head, Some(K::ModuleKw | K::InterfaceKw)))
      .map_or(0, |i| i + 1)
  };
  if stack.len() <= expected_depth {
    return Vec::new();
  }
  stack[expected_depth..]
    .iter()
    .rev()
    .filter(|o| o.tok_idx != open_idx)
    .map(|o| o.delim)
    .collect()
}

fn scan_delimiters_until(model: &FileModel, stop_tok: Option<usize>) -> Vec<OpenDelim> {
  let tokens = &model.parse.tokens;
  let limit = stop_tok.unwrap_or_else(|| tokens.len()).min(tokens.len());
  let mut stack: Vec<OpenDelim> = Vec::new();

  for i in 0..limit {
    let kind = tokens.kinds[i];
    if kind.is_trivia() {
      continue;
    }
    if let Some(delim) = Delim::from_open(kind) {
      let start = tokens.starts[i];
      let end = tokens.starts[i + 1];
      let head = next_non_trivia(model, i + 1).map(|n| tokens.kinds[n]);
      let line = model.lines.position(&model.text, start).line;
      stack.push(OpenDelim {
        delim,
        tok_idx: i,
        start,
        end,
        head,
        line,
      });
    } else if let Some(close) = Delim::from_close(kind) {
      if stack.last().is_some_and(|o| o.delim == close) {
        stack.pop();
      } else if stack.len() >= 2 && stack[stack.len() - 2].delim == close {
        // Recover past a single unclosed inner delimiter if the next closer matches the outer one.
        stack.pop();
        stack.pop();
      }
    }
  }
  stack
}

fn next_non_trivia(model: &FileModel, from: usize) -> Option<usize> {
  let kinds = &model.parse.tokens.kinds;
  (from..kinds.len()).find(|&i| !kinds[i].is_trivia())
}

fn is_decl_token(model: &FileModel, tok_idx: usize, kind: K) -> bool {
  if matches!(
    kind,
    K::ModuleKw
      | K::InterfaceKw
      | K::UseKw
      | K::DefunKw
      | K::DefcapKw
      | K::DefconstKw
      | K::DefschemaKw
      | K::DeftableKw
      | K::DefpactKw
      | K::ImplementsKw
      | K::BlessKw
  ) {
    return true;
  }
  kind == K::Ident
    && model.parse_options.syntax_sugars
    && matches!(
      model.parse.tokens.text(&model.text, tok_idx),
      "defcircuit" | "defledger" | "definit" | "defenum"
    )
}

fn line_indent(text: &str, offset: u32) -> u32 {
  let bytes = text.as_bytes();
  let mut start = (offset as usize).min(bytes.len());
  while start > 0 && bytes[start - 1] != b'\n' {
    start -= 1;
  }
  let indent = text[start..].chars().take_while(|c| *c == ' ' || *c == '\t').count();
  to_u32(indent)
}

fn token_span(model: &FileModel, tok_idx: usize) -> std::ops::Range<u32> {
  let starts = &model.parse.tokens.starts;
  let start = starts.get(tok_idx).copied().unwrap_or(0);
  let end = starts.get(tok_idx + 1).copied().unwrap_or(start);
  start..end
}

fn last_non_trivia_end(model: &FileModel) -> u32 {
  let tokens = &model.parse.tokens;
  for i in (0..tokens.len()).rev() {
    if !tokens.kinds[i].is_trivia() {
      return tokens.starts[i + 1];
    }
  }
  to_u32(model.text.trim_end().len())
}

fn error_span(model: &FileModel, at: ErrorAt) -> std::ops::Range<u32> {
  match at {
    ErrorAt::Token(t) => token_span(model, t as usize),
    ErrorAt::Offset(o) => {
      let start = (o as usize).min(model.text.len());
      let end = model.text[start..]
        .chars()
        .next()
        .map_or(start, |c| start + c.len_utf8());
      to_u32(start)..to_u32(end)
    },
    ErrorAt::Eof => {
      let end = last_non_trivia_end(model);
      end..end
    },
  }
}

fn make_diag(
  model: &FileModel,
  span: std::ops::Range<u32>,
  diag_code: &str,
  message: String,
  related_information: Option<Vec<DiagnosticRelatedInformation>>,
) -> Diagnostic {
  Diagnostic {
    range: model.range(&span),
    severity: Some(DiagnosticSeverity::ERROR),
    code: Some(NumberOrString::String(diag_code.to_owned())),
    source: Some(SOURCE.to_owned()),
    message,
    related_information,
    ..Diagnostic::default()
  }
}

fn format_syntax_error(model: &FileModel, err: SyntaxError) -> String {
  let tokens = &model.parse.tokens;
  match err.kind {
    SyntaxErrorKind::Lex(LexErrorKind::UnexpectedChar { found, .. }) => {
      format!("Unexpected character `{found}`")
    },
    SyntaxErrorKind::Lex(LexErrorKind::OutOfInput { last }) => {
      format!("Unexpected end of file after `{last}`")
    },
    SyntaxErrorKind::Lex(LexErrorKind::String(e)) => {
      format!("Invalid string literal: {}", e.message())
    },
    SyntaxErrorKind::Expected(set) => {
      let expected = describe_expected(set);
      match err.at {
        ErrorAt::Eof => format!("Unexpected end of file: expected {expected}"),
        _ => format!("Expected {expected}, found {}", describe_found(model, err.at)),
      }
    },
    SyntaxErrorKind::NoDefinitions => {
      if model.parse_options.syntax_sugars {
        "Module must declare at least one definition (`defun`, `defcap`, `defschema`, `deftable`, `defpact`, `defconst`, `defcircuit`, `defledger`, `definit`, or `defenum`)"
          .to_owned()
      } else {
        "Module must declare at least one definition (`defun`, `defcap`, `defschema`, `deftable`, `defpact`, or `defconst`)"
          .to_owned()
      }
    },
    SyntaxErrorKind::TooManyCloseParens => "Unexpected `)` — no matching `(`".to_owned(),
    SyntaxErrorKind::UnexpectedInput => {
      format!("Unexpected {} after complete expression", describe_found(model, err.at))
    },
    SyntaxErrorKind::PrecisionOverflow(n) => {
      format!("Decimal literal has too many decimal places ({n}; maximum is 254)")
    },
    SyntaxErrorKind::InvalidBaseType => {
      let tok = err.token_text(&model.text, tokens);
      if model.parse_options.extended_types {
        format!(
          "Unknown type `{tok}`; built-in types are `integer`, `decimal`, `string`, `bool`, `time`, `guard`, `keyset`, `unit`, `list`, `object`, and extended types (`u8`..`u128`, `i64`, `i128`, `field`, `bytes16`/`32`/`64`, `pubkey`, `contract-addr`, `jubjub-point`)"
        )
      } else {
        format!(
          "Unknown type `{tok}`; built-in types are `integer`, `decimal`, `string`, `bool`, `time`, `guard`, `keyset`, `unit`, `list`, and `object`"
        )
      }
    },
  }
}

fn describe_found(model: &FileModel, at: ErrorAt) -> String {
  let tokens = &model.parse.tokens;
  match at {
    ErrorAt::Eof => "end of file".to_owned(),
    ErrorAt::Offset(o) => model
      .text
      .get(o as usize..)
      .and_then(|s| s.chars().next())
      .map_or_else(|| "end of file".to_owned(), |c| format!("`{c}`")),
    ErrorAt::Token(t) => {
      let idx = t as usize;
      let Some(&kind) = tokens.kinds.get(idx) else {
        return "end of file".to_owned();
      };
      let text = tokens.text(&model.text, idx);
      match kind {
        K::Ident | K::Tick => format!("`{text}`"),
        K::Number => format!("number `{text}`"),
        K::String => "string literal".to_owned(),
        _ => {
          let canon = kind.canonical_text();
          if canon.is_empty() {
            format!("`{text}`")
          } else {
            format!("`{canon}`")
          }
        },
      }
    },
  }
}

fn describe_expected(set: TokenSet) -> String {
  let has_expr = set.contains(K::Ident) && set.contains(K::LParen) && set.contains(K::Number);
  let has_module_items = set.contains(K::DefunKw) && set.contains(K::DefcapKw);
  let has_top_items = set.contains(K::ModuleKw) && set.contains(K::InterfaceKw);

  if has_expr && has_top_items {
    return "a top-level declaration or expression".to_owned();
  }
  if has_expr && set.contains(K::RParen) {
    return "an expression or `)`".to_owned();
  }
  if has_expr {
    return "an expression".to_owned();
  }
  if has_module_items {
    return "a module declaration (`defun`, `defcap`, `defschema`, `deftable`, `defconst`, `defpact`, `use`, `implements`, or `bless`)"
      .to_owned();
  }
  if set.contains(K::StepKw) && set.contains(K::StepWithRollbackKw) {
    return "`step` or `step-with-rollback`".to_owned();
  }

  let names: Vec<&'static str> = set.iter().map(friendly_kind_name).filter(|s| !s.is_empty()).collect();
  match names.as_slice() {
    [] => "a valid token".to_owned(),
    [only] => (*only).to_owned(),
    [a, b] => format!("{a} or {b}"),
    [rest @ .., last] if names.len() <= 5 => format!("{}, or {last}", rest.join(", ")),
    many => format!("one of {}", many[..4].join(", ")),
  }
}

fn friendly_kind_name(kind: K) -> &'static str {
  match kind {
    K::Let => "`let`",
    K::LetStar => "`let*`",
    K::Lambda => "`lambda`",
    K::ModuleKw => "`module`",
    K::InterfaceKw => "`interface`",
    K::UseKw => "`use`",
    K::DefunKw => "`defun`",
    K::DefcapKw => "`defcap`",
    K::DefconstKw => "`defconst`",
    K::DefschemaKw => "`defschema`",
    K::DeftableKw => "`deftable`",
    K::DefpactKw => "`defpact`",
    K::BlessKw => "`bless`",
    K::ImplementsKw => "`implements`",
    K::True => "`true`",
    K::False => "`false`",
    K::DocAnn => "`@doc`",
    K::ModelAnn => "`@model`",
    K::EventAnn => "`@event`",
    K::ManagedAnn => "`@managed`",
    K::StepKw => "`step`",
    K::StepWithRollbackKw => "`step-with-rollback`",
    K::LBrace => "`{`",
    K::RBrace => "`}`",
    K::LParen => "`(`",
    K::RParen => "`)`",
    K::LBracket => "`[`",
    K::RBracket => "`]`",
    K::Comma => "`,`",
    K::DynAcc => "`::`",
    K::Colon => "`:`",
    K::BindAssign => "`:=`",
    K::Dot => "`.`",
    K::Ident => "an identifier",
    K::Number => "a number",
    K::String => "a string literal",
    K::Tick => "a symbol",
    _ => "",
  }
}

//! Semantic tokens: every token classified by what it is, names by what
//! they resolve to.
//!
//! Pact's own kinds of name are modifiers on standard types, so a client
//! that knows none of them still colours a capability as a function, a
//! table as a variable and a keyset name as a string.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use kda_pact_syntax::SyntaxKind as K;
use kda_pact_syntax::ast::SyntaxNode;
use lsp_types::{
  SemanticToken, SemanticTokenModifier, SemanticTokenType, SemanticTokens, SemanticTokensDelta,
  SemanticTokensDeltaParams, SemanticTokensEdit, SemanticTokensFullDeltaResult, SemanticTokensLegend,
  SemanticTokensParams, SemanticTokensRangeParams, SemanticTokensRangeResult, SemanticTokensResult, Uri,
};

use crate::lines::to_u32;
use crate::model::{Def, DefKind, LocalKind};
use crate::server::Snapshot;
use crate::workspace::{FileId, Resolved, Workspace};

/// Per-URI cache of the last full semantic-token stream served, backing
/// `textDocument/semanticTokens/full/delta`.
#[derive(Default)]
pub(crate) struct TokenCache {
  entries: Mutex<BTreeMap<String, (String, Vec<SemanticToken>)>>,
  next_id: AtomicU64,
}

impl TokenCache {
  fn next_result_id(&self) -> String {
    self.next_id.fetch_add(1, Ordering::Relaxed).to_string()
  }

  fn store(&self, uri: &Uri, data: &[SemanticToken]) -> String {
    let id = self.next_result_id();
    self
      .entries
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(uri.as_str().to_owned(), (id.clone(), data.to_vec()));
    id
  }

  fn previous(&self, uri: &Uri, result_id: &str) -> Option<Vec<SemanticToken>> {
    let guard = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
    let (id, tokens) = guard.get(uri.as_str())?;
    (id == result_id).then(|| tokens.clone())
  }

  pub(crate) fn remove(&self, uri: &Uri) {
    self
      .entries
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .remove(uri.as_str());
  }
}

const TYPES: [SemanticTokenType; 14] = [
  SemanticTokenType::NAMESPACE,
  SemanticTokenType::TYPE,
  SemanticTokenType::STRUCT,
  SemanticTokenType::INTERFACE,
  SemanticTokenType::FUNCTION,
  SemanticTokenType::PARAMETER,
  SemanticTokenType::VARIABLE,
  SemanticTokenType::PROPERTY,
  SemanticTokenType::KEYWORD,
  SemanticTokenType::STRING,
  SemanticTokenType::NUMBER,
  SemanticTokenType::COMMENT,
  SemanticTokenType::OPERATOR,
  SemanticTokenType::DECORATOR,
];

const MODIFIERS: [SemanticTokenModifier; 9] = [
  SemanticTokenModifier::DECLARATION,
  SemanticTokenModifier::READONLY,
  SemanticTokenModifier::DEFAULT_LIBRARY,
  SemanticTokenModifier::DOCUMENTATION,
  SemanticTokenModifier::new("capability"),
  SemanticTokenModifier::new("table"),
  SemanticTokenModifier::new("keyset"),
  SemanticTokenModifier::new("event"),
  SemanticTokenModifier::new("managed"),
];

#[derive(Clone, Copy)]
#[repr(u32)]
enum Ty {
  Namespace,
  Type,
  Struct,
  Interface,
  Function,
  Parameter,
  Variable,
  Property,
  Keyword,
  String,
  Number,
  Comment,
  Operator,
  Decorator,
}

const DECLARATION: u32 = 1;
const READONLY: u32 = 1 << 1;
const DEFAULT_LIBRARY: u32 = 1 << 2;
const DOCUMENTATION: u32 = 1 << 3;
const CAPABILITY: u32 = 1 << 4;
const TABLE: u32 = 1 << 5;
const KEYSET: u32 = 1 << 6;
const EVENT: u32 = 1 << 7;
const MANAGED: u32 = 1 << 8;

pub(crate) fn legend() -> SemanticTokensLegend {
  SemanticTokensLegend {
    token_types: TYPES.to_vec(),
    token_modifiers: MODIFIERS.to_vec(),
  }
}

fn def_class(def: &Def) -> (Ty, u32) {
  match def.kind {
    DefKind::Defun | DefKind::Defpact | DefKind::Defcircuit | DefKind::Definit => (Ty::Function, 0),
    DefKind::Defcap => {
      let meta = match def.meta.as_deref() {
        Some(m) if m.starts_with("@event") => EVENT,
        Some(m) if m.starts_with("@managed") => MANAGED,
        _ => 0,
      };
      (Ty::Function, CAPABILITY | meta)
    },
    DefKind::Defconst => (Ty::Variable, READONLY),
    DefKind::Defschema => (Ty::Struct, 0),
    DefKind::Deftable | DefKind::Defledger => (Ty::Variable, TABLE),
    DefKind::Defenum => (Ty::Type, 0),
  }
}

fn class(ws: &Workspace, symbol: Resolved, text: &str) -> (Ty, u32) {
  match symbol {
    Resolved::Native if text.starts_with(|c: char| c.is_alphabetic()) => (Ty::Function, DEFAULT_LIBRARY),
    Resolved::Native => (Ty::Operator, DEFAULT_LIBRARY),
    Resolved::TypeName => (Ty::Type, DEFAULT_LIBRARY),
    Resolved::Module(f, m) if ws.module_decl(f, m).interface => (Ty::Interface, 0),
    Resolved::Module(..) | Resolved::Namespace => (Ty::Namespace, 0),
    Resolved::Keyset(..) => (Ty::String, KEYSET),
    Resolved::Def(f, d) => def_class(ws.def(f, d)),
    Resolved::Local(f, l) => match ws.local(f, l).kind {
      LocalKind::Param | LocalKind::Lambda => (Ty::Parameter, 0),
      LocalKind::Let | LocalKind::Bind => (Ty::Variable, 0),
    },
  }
}

/// The string tokens that are docstrings or `@doc` text.
fn doc_strings(node: SyntaxNode<'_>, out: &mut Vec<u32>) {
  for child in node.child_nodes() {
    if matches!(child.kind(), K::DocString | K::DocAnnotation) {
      out.extend(child.token(K::String).map(kda_pact_syntax::ast::SyntaxToken::offset));
    } else {
      doc_strings(child, out);
    }
  }
}

/// Offsets of contextual extended keywords (`defcircuit`, `defledger`,
/// `definit`, `defenum`, `match`, `witness`).
fn extended_keywords(node: SyntaxNode<'_>, out: &mut BTreeMap<u32, (Ty, u32)>) {
  if matches!(
    node.kind(),
    K::Defcircuit | K::Defledger | K::Definit | K::Defenum | K::MatchExpr | K::WitnessParamGroup
  ) && let Some(kw) = node.token(K::Ident)
  {
    out.insert(kw.offset(), (Ty::Keyword, 0));
  }
  for child in node.child_nodes() {
    extended_keywords(child, out);
  }
}

/// Names classified by start offset.
fn names(ws: &Workspace, file: FileId) -> BTreeMap<u32, (Ty, u32)> {
  let model = ws.model(file);
  let mut out = BTreeMap::new();
  for r in &model.refs {
    if let Some(symbol) = ws.resolve(file, r) {
      let text = model.slice(&r.span);
      let entry =
        if matches!(symbol, Resolved::Native) && model.parse_options.syntax_sugars && matches!(text, "when" | "unless")
        {
          (Ty::Keyword, 0)
        } else {
          class(ws, symbol, text)
        };
      out.insert(r.span.start, entry);
    }
  }
  for m in &model.modules {
    let ty = if m.interface { Ty::Interface } else { Ty::Namespace };
    out.insert(m.name_span.start, (ty, DECLARATION));
  }
  for d in &model.defs {
    if d.kind != DefKind::Definit {
      let (ty, mods) = def_class(d);
      out.insert(d.name_span.start, (ty, mods | DECLARATION));
    }
    if d.kind == DefKind::Defschema {
      for f in &d.params {
        out.insert(f.span.start, (Ty::Property, DECLARATION));
      }
    } else if d.kind == DefKind::Defenum {
      for v in &d.params {
        out.insert(v.span.start, (Ty::Property, DECLARATION | READONLY));
      }
    }
  }
  for l in &model.locals {
    let ty = match l.kind {
      LocalKind::Param | LocalKind::Lambda => Ty::Parameter,
      LocalKind::Let | LocalKind::Bind => Ty::Variable,
    };
    out.insert(l.span.start, (ty, DECLARATION));
  }
  if model.parse_options.syntax_sugars {
    extended_keywords(model.root(), &mut out);
  }
  out
}

fn encode(ws: &Workspace, file: FileId, within: Option<&std::ops::Range<u32>>) -> Vec<SemanticToken> {
  let model = ws.model(file);
  let names = names(ws, file);
  let mut docs = Vec::new();
  doc_strings(SyntaxNode::root(&model.text, &model.parse), &mut docs);
  let tokens = &model.parse.tokens;
  let mut out = Vec::new();
  let (mut line, mut col) = (0, 0);
  for i in 0..tokens.len() {
    let start = tokens.starts[i];
    let end = tokens.starts[i + 1];
    if within.as_ref().is_some_and(|r| end <= r.start || start >= r.end) {
      continue;
    }
    let kind = tokens.kinds[i];
    let class = match kind {
      K::Comment => Some((Ty::Comment, 0)),
      K::String if docs.binary_search(&start).is_ok() => Some((Ty::String, DOCUMENTATION)),
      K::String | K::Tick => Some((Ty::String, 0)),
      K::Number => Some((Ty::Number, 0)),
      K::Ident => names.get(&start).copied(),
      k if k.is_token() && !k.canonical_text().is_empty() && k.canonical_text().starts_with(char::is_alphabetic) => {
        Some((Ty::Keyword, 0))
      },
      K::DocAnn | K::ModelAnn | K::EventAnn | K::ManagedAnn => Some((Ty::Decorator, 0)),
      _ => None,
    };
    let Some((ty, mods)) = class else { continue };
    // Tokens may not span lines, so a multi-line string is one per line.
    let text = &model.text[start as usize..end as usize];
    let mut offset = start;
    for piece in text.split_inclusive('\n') {
      let content = piece.trim_end_matches(['\n', '\r']);
      let length = to_u32(content.encode_utf16().count());
      if length > 0 {
        let pos = model.lines.position(&model.text, offset);
        let delta_line = pos.line - line;
        let delta_start = if delta_line == 0 {
          pos.character - col
        } else {
          pos.character
        };
        out.push(SemanticToken {
          delta_line,
          delta_start,
          length,
          token_type: ty as u32,
          token_modifiers_bitset: mods,
        });
        (line, col) = (pos.line, pos.character);
      }
      offset += to_u32(piece.len());
    }
  }
  out
}

pub(crate) fn full(s: &Snapshot, p: &SemanticTokensParams) -> Option<SemanticTokensResult> {
  let file = s.ws.lookup(&p.text_document.uri)?;
  let data = encode(&s.ws, file, None);
  let result_id = s.tokens.store(&p.text_document.uri, &data);
  Some(SemanticTokensResult::Tokens(SemanticTokens {
    result_id: Some(result_id),
    data,
  }))
}

pub(crate) fn full_delta(s: &Snapshot, p: &SemanticTokensDeltaParams) -> Option<SemanticTokensFullDeltaResult> {
  let file = s.ws.lookup(&p.text_document.uri)?;
  let new = encode(&s.ws, file, None);
  let prev = s.tokens.previous(&p.text_document.uri, &p.previous_result_id);
  let result_id = s.tokens.store(&p.text_document.uri, &new);
  let Some(old) = prev else {
    return Some(SemanticTokensFullDeltaResult::Tokens(SemanticTokens {
      result_id: Some(result_id),
      data: new,
    }));
  };
  let edits = diff_tokens(&old, &new);
  Some(SemanticTokensFullDeltaResult::TokensDelta(SemanticTokensDelta {
    result_id: Some(result_id),
    edits,
  }))
}

/// Computes a minimal single-range edit transforming `old` into `new`.
/// Indices in `SemanticTokensEdit` count individual `u32` fields (5 per token).
fn diff_tokens(old: &[SemanticToken], new: &[SemanticToken]) -> Vec<SemanticTokensEdit> {
  let prefix = old.iter().zip(new.iter()).take_while(|(a, b)| a == b).count();
  if prefix == old.len() && prefix == new.len() {
    return Vec::new();
  }
  let max_suffix = old.len().min(new.len()) - prefix;
  let suffix = old[old.len() - max_suffix..]
    .iter()
    .rev()
    .zip(new[new.len() - max_suffix..].iter().rev())
    .take_while(|(a, b)| a == b)
    .count();
  let delete_tokens = old.len() - prefix - suffix;
  let insert_slice = &new[prefix..new.len() - suffix];
  vec![SemanticTokensEdit {
    start: to_u32(prefix * 5),
    delete_count: to_u32(delete_tokens * 5),
    data: (!insert_slice.is_empty()).then(|| insert_slice.to_vec()),
  }]
}

pub(crate) fn range(ws: &Workspace, p: &SemanticTokensRangeParams) -> Option<SemanticTokensRangeResult> {
  let file = ws.lookup(&p.text_document.uri)?;
  let model = ws.model(file);
  let within = model.offset(p.range.start)..model.offset(p.range.end);
  Some(SemanticTokensRangeResult::Tokens(SemanticTokens {
    result_id: None,
    data: encode(ws, file, Some(&within)),
  }))
}

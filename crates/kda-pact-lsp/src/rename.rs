//! Rename, for every named thing: locals, module members, modules and
//! interfaces, and keyset names in strings.

use std::collections::BTreeMap;

use kda_pact_syntax::{SyntaxKind, lex};
use lsp_types::{
  AnnotatedTextEdit, DocumentChanges, OneOf, OptionalVersionedTextDocumentIdentifier, PrepareRenameResponse,
  RenameParams, TextDocumentEdit, TextDocumentPositionParams, TextEdit, WorkspaceEdit,
};

use crate::lines::to_u32;
use crate::model::{DefKind, Span, is_native};
use crate::server::{Snapshot, locate};
use crate::workspace::{FileId, Resolved, Workspace};

/// The symbol a rename at `at` would rename, and the span of the text the
/// new name replaces there.
fn renamable(ws: &Workspace, at: &TextDocumentPositionParams) -> Result<(Resolved, FileId, Span), String> {
  let (file, offset) = locate(ws, at).ok_or("the document is not open")?;
  let model = ws.model(file);
  let offset = definition_keyword(model, offset).unwrap_or(offset);
  let symbol = ws.symbol_at(file, offset).ok_or("there is nothing to rename here")?;
  if let Resolved::Def(f, d) = symbol
    && ws.def(f, d).kind == DefKind::Definit
  {
    return Err("the `definit` constructor cannot be renamed".to_owned());
  }
  match symbol {
    Resolved::Local(..) | Resolved::Def(..) | Resolved::Module(..) => {
      let token = model.token_at(offset).ok_or("there is nothing to rename here")?;
      let start = token.offset();
      let end = start + to_u32(token.text().len());
      let span = if token.kind() == SyntaxKind::Tick && model.is_punned_tick_at(start) {
        start + 1..end
      } else {
        start..end
      };
      Ok((symbol, file, span))
    },
    Resolved::Keyset(f, k) => {
      let span = ws.model(f).keysets[k as usize].span.clone();
      Ok((symbol, f, span.start + 1..span.end - 1))
    },
    Resolved::Native => Err("a native cannot be renamed".to_owned()),
    Resolved::TypeName => Err("a built-in type cannot be renamed".to_owned()),
    Resolved::Namespace => Err("a namespace is defined on chain and cannot be renamed".to_owned()),
  }
}

/// The offset of the name of the definition whose keyword (`defun`,
/// `defcap`, ...) is at `offset`: a rename there renames the definition,
/// as in the reference's server.
fn definition_keyword(model: &crate::model::FileModel, offset: u32) -> Option<u32> {
  use SyntaxKind as K;
  let token = model.token_at(offset)?;
  let is_kw = matches!(
    token.kind(),
    K::DefunKw | K::DefcapKw | K::DefpactKw | K::DefconstKw | K::DefschemaKw | K::DeftableKw
  ) || (token.kind() == K::Ident
    && model.parse_options.syntax_sugars
    && matches!(token.text(), "defcircuit" | "defledger" | "defenum"));
  if !is_kw {
    return None;
  }
  let def = model.def_at(offset)?;
  Some(model.defs[def as usize].name_span.start)
}

pub(crate) fn prepare(ws: &Workspace, p: &TextDocumentPositionParams) -> Result<Option<PrepareRenameResponse>, String> {
  let (_, file, span) = renamable(ws, p)?;
  let model = ws.model(file);
  Ok(Some(PrepareRenameResponse::RangeWithPlaceholder {
    range: model.range(&span),
    placeholder: model.slice(&span).to_owned(),
  }))
}

/// Whether `name` lexes as one identifier that names no native.
fn valid_name(name: &str, script: bool) -> bool {
  let (tokens, errors) = lex(name);
  errors.is_empty() && tokens.len() == 1 && tokens.kinds[0] == SyntaxKind::Ident && !is_native(name, script)
}

/// A keyset name is any string the reference accepts as one; it must
/// stay one string literal without escapes.
fn valid_keyset(name: &str) -> bool {
  !name.is_empty() && !name.contains(['"', '\\']) && !name.contains(char::is_whitespace)
}

/// Why `new` cannot replace the name of `symbol`, if it cannot.
fn conflict(ws: &Workspace, symbol: Resolved, new: &str) -> Option<String> {
  match symbol {
    Resolved::Def(f, d) => {
      let def = ws.def(f, d);
      ws.model(f)
        .def_in(def.module, new)
        .map(|_| format!("`{new}` is already defined here"))
    },
    Resolved::Module(f, m) => {
      let decl = ws.module_decl(f, m);
      let name = crate::model::ModName {
        namespace: decl.name.namespace.clone(),
        name: new.to_owned(),
      };
      ws.find_module(f, &name)
        .map(|_| format!("a module `{name}` already exists"))
    },
    _ => None,
  }
}

pub(crate) fn rename(s: &Snapshot, p: &RenameParams) -> Result<Option<WorkspaceEdit>, String> {
  let ws = &s.ws;
  let (symbol, file, _) = renamable(ws, &p.text_document_position)?;
  let valid = match symbol {
    Resolved::Keyset(..) => valid_keyset(&p.new_name),
    _ => valid_name(&p.new_name, ws.model(file).script),
  };
  if !valid {
    return Err(format!("`{}` is not a valid name here", p.new_name));
  }
  if let Some(why) = conflict(ws, symbol, &p.new_name) {
    return Err(why);
  }
  let refs = ws.references_cancellable(symbol, true, &|| s.cancelled());
  if s.cancelled() {
    return Ok(None);
  }
  if refs.iter().any(|(f, _)| ws.read_only(*f)) {
    return Err("this name is also used in a package's sources, which are read-only".to_owned());
  }
  let mut edits: BTreeMap<FileId, Vec<OneOf<TextEdit, AnnotatedTextEdit>>> = BTreeMap::new();
  for (f, span) in refs {
    let model = ws.model(f);
    let (span, new_text) = match symbol {
      Resolved::Keyset(..) => (span.start + 1..span.end - 1, p.new_name.clone()),
      _ if model.is_punned_ref(&span) => {
        let key = model.slice(&span);
        (span, format!("{key}: {}", p.new_name))
      },
      _ => (span, p.new_name.clone()),
    };
    edits.entry(f).or_default().push(OneOf::Left(TextEdit {
      range: model.range(&span),
      new_text,
    }));
  }
  let documents = edits
    .into_iter()
    .map(|(f, edits)| TextDocumentEdit {
      text_document: OptionalVersionedTextDocumentIdentifier {
        uri: ws.file(f).uri.clone(),
        version: ws.file(f).version,
      },
      edits,
    })
    .collect();
  Ok(Some(WorkspaceEdit {
    document_changes: Some(DocumentChanges::Edits(documents)),
    ..WorkspaceEdit::default()
  }))
}

//! Go to definition, find references, highlights, rename and formatting.

use std::collections::BTreeMap;
use std::path::Path;

use kda_pact_fmt::{FormatOptions, format as format_source};
use kda_pact_syntax::{Entry, SyntaxKind, lex};
use lsp_types::{
  AnnotatedTextEdit, DocumentChanges, DocumentFormattingParams, DocumentHighlight, DocumentHighlightKind,
  DocumentHighlightParams, GotoDefinitionParams, GotoDefinitionResponse, Location, OneOf,
  OptionalVersionedTextDocumentIdentifier, PrepareRenameResponse, ReferenceParams, RenameParams, TextDocumentEdit,
  TextDocumentPositionParams, TextEdit, WorkspaceEdit,
};

use crate::model::{Span, is_native};
use crate::server::locate;
use crate::workspace::{FileId, Resolved, Workspace, path_to_uri};

fn location(ws: &Workspace, file: FileId, span: &Span) -> Location {
  Location {
    uri: ws.file(file).uri.clone(),
    range: ws.model(file).range(span),
  }
}

/// Where a symbol is declared.
pub(crate) fn declaration(ws: &Workspace, symbol: Resolved) -> Option<(FileId, Span)> {
  match symbol {
    Resolved::Local(f, l) => Some((f, ws.local(f, l).span.clone())),
    Resolved::Def(f, d) => Some((f, ws.def(f, d).name_span.clone())),
    Resolved::Module(f, m) => Some((f, ws.module_decl(f, m).name_span.clone())),
    Resolved::Native | Resolved::TypeName | Resolved::Namespace => None,
  }
}

pub(crate) fn definition(ws: &Workspace, p: &GotoDefinitionParams) -> Option<GotoDefinitionResponse> {
  let (file, offset) = locate(ws, &p.text_document_position_params)?;
  let model = ws.model(file);
  if let Some((_, path)) = model.loads.iter().find(|(s, _)| s.start <= offset && offset < s.end) {
    let base = ws
      .file(file)
      .path
      .as_ref()
      .and_then(|p| p.parent().map(Path::to_path_buf));
    let target = base.map_or_else(|| Path::new(path).to_path_buf(), |b| b.join(path));
    return path_to_uri(&target).filter(|_| target.is_file()).map(|uri| {
      GotoDefinitionResponse::Scalar(Location {
        uri,
        range: lsp_types::Range::default(),
      })
    });
  }

  ws.symbol_at(file, offset)
    .and_then(|s| declaration(ws, s))
    .map(|(f, span)| GotoDefinitionResponse::Scalar(location(ws, f, &span)))
}

pub(crate) fn references(ws: &Workspace, p: &ReferenceParams) -> Option<Vec<Location>> {
  let (file, offset) = locate(ws, &p.text_document_position)?;
  let symbol = ws.symbol_at(file, offset)?;
  let refs = ws.references(symbol, p.context.include_declaration);
  Some(refs.iter().map(|(f, s)| location(ws, *f, s)).collect())
}

pub(crate) fn highlight(ws: &Workspace, p: &DocumentHighlightParams) -> Option<Vec<DocumentHighlight>> {
  let (file, offset) = locate(ws, &p.text_document_position_params)?;
  let symbol = ws.symbol_at(file, offset)?;
  let declared = declaration(ws, symbol);
  let model = ws.model(file);
  let highlights = ws
    .references(symbol, true)
    .into_iter()
    .filter(|(f, _)| *f == file)
    .map(|(f, span)| DocumentHighlight {
      range: model.range(&span),
      kind: Some(if declared.as_ref() == Some(&(f, span)) {
        DocumentHighlightKind::WRITE
      } else {
        DocumentHighlightKind::READ
      }),
    })
    .collect();
  Some(highlights)
}

/// The symbol a rename at `at` would rename: a local or a module member.
fn renamable(ws: &Workspace, at: &TextDocumentPositionParams) -> Option<(Resolved, FileId, Span)> {
  let (file, offset) = locate(ws, at)?;
  let symbol = ws.symbol_at(file, offset)?;
  if !matches!(symbol, Resolved::Local(..) | Resolved::Def(..)) {
    return None;
  }
  let token = ws.model(file).token_at(offset)?;
  let start = token.offset();
  Some((symbol, file, start..start + crate::lines::to_u32(token.text().len())))
}

pub(crate) fn prepare_rename(
  ws: &Workspace,
  p: &TextDocumentPositionParams,
) -> Result<Option<PrepareRenameResponse>, String> {
  let Some((_, file, span)) = renamable(ws, p) else {
    return Err("only locals and module members can be renamed".to_owned());
  };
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

pub(crate) fn rename(ws: &Workspace, p: &RenameParams) -> Result<Option<WorkspaceEdit>, String> {
  let Some((symbol, file, _)) = renamable(ws, &p.text_document_position) else {
    return Err("only locals and module members can be renamed".to_owned());
  };
  if !valid_name(&p.new_name, ws.model(file).script) {
    return Err(format!("`{}` is not a name that can be bound", p.new_name));
  }
  let mut edits: BTreeMap<FileId, Vec<OneOf<TextEdit, AnnotatedTextEdit>>> = BTreeMap::new();
  for (f, span) in ws.references(symbol, true) {
    edits.entry(f).or_default().push(OneOf::Left(TextEdit {
      range: ws.model(f).range(&span),
      new_text: p.new_name.clone(),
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

/// The whole document formatted, as one edit covering only what changed.
/// A document that does not parse is left alone.
pub(crate) fn format(ws: &Workspace, p: &DocumentFormattingParams) -> Option<Vec<TextEdit>> {
  let file = ws.lookup(&p.text_document.uri)?;
  let model = ws.model(file);
  let options = FormatOptions {
    entry: if model.script { Entry::Repl } else { Entry::Program },
    ..FormatOptions::default()
  };
  let Ok(formatted) = format_source(&model.text, &options) else {
    return None;
  };
  let old = &*model.text;
  if formatted == old {
    return Some(Vec::new());
  }
  let mut prefix = old.bytes().zip(formatted.bytes()).take_while(|(a, b)| a == b).count();
  while !old.is_char_boundary(prefix) || !formatted.is_char_boundary(prefix) {
    prefix -= 1;
  }
  let max_suffix = old.len().min(formatted.len()) - prefix;
  let mut suffix = old
    .bytes()
    .rev()
    .zip(formatted.bytes().rev())
    .take(max_suffix)
    .take_while(|(a, b)| a == b)
    .count();
  while !old.is_char_boundary(old.len() - suffix) || !formatted.is_char_boundary(formatted.len() - suffix) {
    suffix -= 1;
  }
  let span = crate::lines::to_u32(prefix)..crate::lines::to_u32(old.len() - suffix);
  Some(vec![TextEdit {
    range: model.range(&span),
    new_text: formatted[prefix..formatted.len() - suffix].to_owned(),
  }])
}

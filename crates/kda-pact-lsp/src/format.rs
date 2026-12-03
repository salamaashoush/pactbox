//! Formatting through `kda-pact-fmt`: the document, the top-level forms a
//! range touches, and the form a closing parenthesis completes.

use kda_pact_fmt::{FormatOptions, format as format_source};
use kda_pact_syntax::Entry;
use lsp_types::{DocumentFormattingParams, DocumentOnTypeFormattingParams, DocumentRangeFormattingParams, TextEdit};

use crate::lines::to_u32;
use crate::model::{FileModel, Span};
use crate::workspace::Workspace;

fn options(model: &FileModel) -> FormatOptions {
  FormatOptions {
    entry: if model.script { Entry::Repl } else { Entry::Program },
    parse_options: model.parse_options,
    ..FormatOptions::default()
  }
}

/// The whole document formatted, as one edit covering only what changed.
/// A document that does not parse is left alone.
pub(crate) fn document(ws: &Workspace, p: &DocumentFormattingParams) -> Option<Vec<TextEdit>> {
  let file = ws.lookup(&p.text_document.uri)?;
  let model = ws.model(file);
  let formatted = format_source(&model.text, &options(model)).ok()?;
  Some(minimal_edit(model, &model.text, 0, &formatted).into_iter().collect())
}

/// The top-level forms that overlap `range`, each formatted on its own:
/// a top-level form starts at the margin, so it lays out alone as it does
/// in the file. A form with a syntax error is left alone.
fn forms(model: &FileModel, range: &Span) -> Vec<TextEdit> {
  let mut edits = Vec::new();
  for item in model.root().child_nodes() {
    let span = item.byte_range();
    if span.end < range.start || span.start > range.end || span.is_empty() {
      continue;
    }
    let text = model.slice(&span);
    let Ok(formatted) = format_source(text, &options(model)) else {
      continue;
    };
    edits.extend(minimal_edit(model, text, span.start, formatted.trim_end_matches('\n')));
  }
  edits
}

pub(crate) fn range(ws: &Workspace, p: &DocumentRangeFormattingParams) -> Option<Vec<TextEdit>> {
  let file = ws.lookup(&p.text_document.uri)?;
  let model = ws.model(file);
  let span = model.offset(p.range.start)..model.offset(p.range.end);
  Some(forms(model, &span))
}

/// After a `)` that closes a top-level form, that form formatted.
pub(crate) fn on_type(ws: &Workspace, p: &DocumentOnTypeFormattingParams) -> Option<Vec<TextEdit>> {
  let file = ws.lookup(&p.text_document_position.text_document.uri)?;
  let model = ws.model(file);
  let offset = model.offset(p.text_document_position.position);
  let closed = model
    .root()
    .child_nodes()
    .find(|n| n.byte_range().end == offset && n.text().ends_with(')'))?;
  let span = closed.byte_range();
  Some(forms(model, &(span.end..span.end)))
}

/// The edit turning `old`, which starts at `base` in the document, into
/// `formatted`: the changed middle only, so the cursor and the rest of
/// the text stay where they are.
fn minimal_edit(model: &FileModel, old: &str, base: u32, formatted: &str) -> Option<TextEdit> {
  if formatted == old {
    return None;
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
  let span = base + to_u32(prefix)..base + to_u32(old.len() - suffix);
  Some(TextEdit {
    range: model.range(&span),
    new_text: formatted[prefix..formatted.len() - suffix].to_owned(),
  })
}

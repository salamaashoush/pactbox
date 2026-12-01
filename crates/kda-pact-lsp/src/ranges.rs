//! Folding ranges and expand-selection, both read off the syntax tree.

use kda_pact_syntax::SyntaxKind as K;
use kda_pact_syntax::ast::SyntaxNode;
use lsp_types::{FoldingRange, FoldingRangeKind, FoldingRangeParams, SelectionRange, SelectionRangeParams};

use crate::model::{FileModel, Span};
use crate::workspace::Workspace;

fn foldable(kind: K) -> bool {
  matches!(
    kind,
    K::Module
      | K::Interface
      | K::Defun
      | K::Defcap
      | K::Defconst
      | K::Defschema
      | K::Deftable
      | K::Defpact
      | K::Step
      | K::StepWithRollback
      | K::LetExpr
      | K::LambdaExpr
      | K::App
      | K::List
      | K::Object
      | K::Binding
      | K::ModelAnnotation
      | K::DocAnnotation
      | K::DocString
      | K::StringLit
  )
}

fn fold_nodes(model: &FileModel, node: SyntaxNode<'_>, out: &mut Vec<FoldingRange>) {
  for child in node.child_nodes() {
    let span = child.byte_range();
    if foldable(child.kind()) && !span.is_empty() {
      let start = model.lines.position(&model.text, span.start).line;
      let end = model.lines.position(&model.text, span.end).line;
      if end > start && out.last().is_none_or(|last| last.start_line != start) {
        out.push(FoldingRange {
          start_line: start,
          start_character: None,
          end_line: end,
          end_character: None,
          kind: (child.kind() == K::ModelAnnotation).then_some(FoldingRangeKind::Region),
          collapsed_text: None,
        });
      }
    }
    fold_nodes(model, child, out);
  }
}

/// Runs of two or more whole-line comments.
fn fold_comments(model: &FileModel, out: &mut Vec<FoldingRange>) {
  let tokens = &model.parse.tokens;
  let mut run: Option<(u32, u32)> = None;
  let mut flush = |run: &mut Option<(u32, u32)>| {
    if let Some((start, end)) = run.take()
      && end > start
    {
      out.push(FoldingRange {
        start_line: start,
        start_character: None,
        end_line: end,
        end_character: None,
        kind: Some(FoldingRangeKind::Comment),
        collapsed_text: None,
      });
    }
  };
  for i in 0..tokens.len() {
    match tokens.kinds[i] {
      K::Comment => {
        let line = model.lines.position(&model.text, tokens.starts[i]).line;
        run = match run {
          Some((start, end)) if end + 1 == line => Some((start, line)),
          _ => {
            flush(&mut run);
            Some((line, line))
          },
        };
      },
      K::Whitespace => {},
      _ => flush(&mut run),
    }
  }
  flush(&mut run);
}

pub(crate) fn folding(ws: &Workspace, p: &FoldingRangeParams) -> Option<Vec<FoldingRange>> {
  let file = ws.lookup(&p.text_document.uri)?;
  let model = ws.model(file);
  let mut out = Vec::new();
  fold_nodes(model, model.root(), &mut out);
  fold_comments(model, &mut out);
  out.sort_by_key(|r| (r.start_line, std::cmp::Reverse(r.end_line)));
  Some(out)
}

/// The spans enclosing `offset`, innermost first: the token, then each
/// node around it out to the whole file.
fn enclosing(model: &FileModel, offset: u32) -> Vec<Span> {
  let mut chain: Vec<Span> = Vec::new();
  let mut node = model.root();
  'descend: loop {
    let span = node.byte_range();
    if chain.last() != Some(&span) && !span.is_empty() {
      chain.push(span);
    }
    for child in node.child_nodes() {
      let r = child.byte_range();
      if r.start <= offset && offset < r.end {
        node = child;
        continue 'descend;
      }
    }
    break;
  }
  if let Some(t) = model.token_at(offset) {
    let span = t.offset()..t.offset() + crate::lines::to_u32(t.text().len());
    if chain.last() != Some(&span) {
      chain.push(span);
    }
  }
  chain.reverse();
  chain
}

pub(crate) fn selection(ws: &Workspace, p: &SelectionRangeParams) -> Option<Vec<SelectionRange>> {
  let file = ws.lookup(&p.text_document.uri)?;
  let model = ws.model(file);
  Some(
    p.positions
      .iter()
      .map(|&pos| {
        let chain = enclosing(model, model.offset(pos));
        let mut range: Option<SelectionRange> = None;
        for span in chain.iter().rev() {
          range = Some(SelectionRange {
            range: model.range(span),
            parent: range.map(Box::new),
          });
        }
        range.unwrap_or(SelectionRange {
          range: lsp_types::Range::new(pos, pos),
          parent: None,
        })
      })
      .collect(),
  )
}

/// `textDocument/linkedEditingRange`: returns every occurrence of a local
/// variable inside the current document so editors can edit them together.
pub(crate) fn linked_editing(
  ws: &Workspace,
  p: &lsp_types::LinkedEditingRangeParams,
) -> Option<lsp_types::LinkedEditingRanges> {
  let (file, offset) = crate::server::locate(ws, &p.text_document_position_params)?;
  let symbol = ws.symbol_at(file, offset)?;
  let crate::workspace::Resolved::Local(..) = symbol else {
    return None;
  };
  let model = ws.model(file);
  let mut spans = ws.references_in_file(file, symbol, true);
  if spans.len() < 2 {
    return None;
  }
  spans.sort_by_key(|s| s.start);
  spans.dedup();
  Some(lsp_types::LinkedEditingRanges {
    ranges: spans.iter().map(|s| model.range(s)).collect(),
    word_pattern: Some(r"[A-Za-z%#+\-_&$@<>=^?*!|/~][\w%#+\-&$@<>=^?*!|/~]*".to_owned()),
  })
}

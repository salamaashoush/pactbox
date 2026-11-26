//! Signature help inside an application: the callee's parameters, with the
//! one being written active.

use kda_pact_syntax::SyntaxKind as K;
use kda_pact_syntax::ast::{App, Expr, SyntaxNode};
use lsp_types::{
  Documentation, MarkupContent, MarkupKind, ParameterInformation, ParameterLabel, SignatureHelp, SignatureHelpParams,
  SignatureInformation,
};

use crate::docs;
use crate::hover::signature;
use crate::lines::to_u32;
use crate::server::locate;
use crate::workspace::{Resolved, Workspace};

/// The innermost application whose parentheses enclose `offset`.
pub(crate) fn enclosing_app(root: SyntaxNode<'_>, offset: u32) -> Option<App<'_>> {
  let mut found = None;
  let mut node = root;
  'descend: loop {
    for child in node.child_nodes() {
      let range = child.byte_range();
      let closed = child.token(K::RParen).is_some();
      let inside = range.start < offset && (offset < range.end || (!closed && offset == range.end));
      if inside {
        if child.kind() == K::App {
          found = Some(App(child));
        }
        node = child;
        continue 'descend;
      }
    }
    return found;
  }
}

/// The index of the argument at `offset`: the one under the cursor, or the
/// next one when the cursor is between arguments.
pub(crate) fn active_argument(app: App<'_>, offset: u32) -> u32 {
  let mut index = 0;
  for arg in app.args() {
    let range = arg.syntax().byte_range();
    if range.start < offset && offset <= range.end {
      return index;
    }
    if range.end < offset {
      index += 1;
    }
  }
  index
}

fn markdown(value: String) -> Documentation {
  Documentation::MarkupContent(MarkupContent {
    kind: MarkupKind::Markdown,
    value,
  })
}

/// Splits a documented form such as `(fold app init [list])` into its
/// parameters, as UTF-16 offsets into the form.
fn form_parameters(form: &str, native: &str) -> Vec<ParameterInformation> {
  let args = docs::arguments(native);
  let inner = form.strip_prefix('(').unwrap_or(form);
  let inner = inner.strip_suffix(')').unwrap_or(inner);
  let mut out = Vec::new();
  let mut offset = to_u32(form.len() - form.trim_start_matches('(').len());
  for (i, word) in inner.split(' ').enumerate() {
    let start = offset;
    offset += to_u32(word.encode_utf16().count()) + 1;
    if i == 0 || word.is_empty() {
      continue;
    }
    let bare = word.trim_matches(|c| matches!(c, '[' | ']' | '{' | '}' | '<' | '>'));
    let doc = args
      .iter()
      .find(|a| a.name == bare)
      .map(|a| markdown(format!("{}: {}", a.ty, a.description)));
    out.push(ParameterInformation {
      label: ParameterLabel::LabelOffsets([start, start + to_u32(word.encode_utf16().count())]),
      documentation: doc,
    });
  }
  out
}

pub(crate) fn signatures(ws: &Workspace, symbol: Resolved, name: &str) -> Vec<SignatureInformation> {
  match symbol {
    Resolved::Native => docs::syntax(name)
      .into_iter()
      .map(|form| SignatureInformation {
        label: form.to_owned(),
        documentation: None,
        parameters: Some(form_parameters(form, name)),
        active_parameter: None,
      })
      .collect(),
    Resolved::Def(f, d) => {
      let def = ws.def(f, d);
      let mut label = format!("({}", def.name);
      let mut parameters = Vec::new();
      for p in &def.params {
        label.push(' ');
        let start = to_u32(label.encode_utf16().count());
        label.push_str(&p.name);
        if let Some(ty) = &p.ty {
          label.push(':');
          label.push_str(ty);
        }
        parameters.push(ParameterInformation {
          label: ParameterLabel::LabelOffsets([start, to_u32(label.encode_utf16().count())]),
          documentation: None,
        });
      }
      label.push(')');
      if let Some(ty) = &def.ty {
        label.push(':');
        label.push_str(ty);
      }
      let documentation = Some(markdown(match &def.docs {
        Some(docs) => format!("```pact\n{}\n```\n\n{docs}", signature(def)),
        None => format!("```pact\n{}\n```", signature(def)),
      }));
      vec![SignatureInformation {
        label,
        documentation,
        parameters: Some(parameters),
        active_parameter: None,
      }]
    },
    _ => Vec::new(),
  }
}

pub(crate) fn signature_help(ws: &Workspace, p: &SignatureHelpParams) -> Option<SignatureHelp> {
  let (file, offset) = locate(ws, &p.text_document_position_params)?;
  let model = ws.model(file);
  let app = enclosing_app(SyntaxNode::root(&model.text, &model.parse), offset)?;
  let Some(Expr::Var(head)) = app.head() else {
    return None;
  };
  let name = head.0.tokens().filter(|t| t.kind() == K::Ident).last()?;
  if offset <= name.offset() + to_u32(name.text().len()) {
    return None;
  }
  let symbol = ws.symbol_at(file, name.offset())?;
  let sigs = signatures(ws, symbol, name.text());
  if sigs.is_empty() {
    return None;
  }
  let active = active_argument(app, offset);
  let chosen = sigs
    .iter()
    .position(|s| s.parameters.as_ref().is_some_and(|p| to_u32(p.len()) > active))
    .unwrap_or(sigs.len() - 1);
  Some(SignatureHelp {
    signatures: sigs,
    active_signature: Some(to_u32(chosen)),
    active_parameter: Some(active),
  })
}

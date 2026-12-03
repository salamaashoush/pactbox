//! Inlay hints: parameter names at call sites, and the types the checker
//! inferred where a definition leaves them unannotated. A type hint
//! carries the edit that writes it into the source.

use kda_pact_syntax::SyntaxKind as K;
use kda_pact_syntax::ast::{App, Expr, NameParts, SyntaxNode};
use kda_pact_value::Type;
use lsp_types::{InlayHint, InlayHintKind, InlayHintLabel, InlayHintParams, TextEdit};

use crate::docs;
use crate::hover::{inferred_local, inferred_params, inferred_result};
use crate::model::{DefKind, FileModel, LocalKind, ModName, Span};
use crate::server::Snapshot;
use crate::workspace::{FileId, Resolved, Workspace};

/// `ty` as an annotation written in the module `own`: schemas of `own`
/// by their bare name. `None` for what no annotation can say: a
/// capability token, an unknown type, an inferred row with no schema.
pub(crate) fn annotation(ty: &Type, own: Option<&ModName>) -> Option<String> {
  let schema = |s: &kda_pact_value::Schema| -> Option<String> {
    if s.name.name.is_empty() {
      return None;
    }
    let module = &s.name.module;
    let same = own
      .is_some_and(|o| *o.name == *module.name && o.namespace.as_deref() == module.namespace.as_ref().map(|n| &*n.0));
    Some(if same {
      s.name.name.to_string()
    } else {
      format!("{module}.{}", s.name.name)
    })
  };
  Some(match ty {
    Type::Prim(_) | Type::AnyList | Type::AnyObject | Type::ModRef(_) => ty.to_string(),
    Type::List(t) => format!("[{}]", annotation(t, own)?),
    Type::Object(s) => format!("object{{{}}}", schema(s)?),
    Type::Table(s) => format!("table{{{}}}", schema(s)?),
    Type::CapToken | Type::Any => return None,
  })
}

fn type_hint(model: &FileModel, at: u32, text: &str) -> InlayHint {
  let position = model.lines.position(&model.text, at);
  InlayHint {
    position,
    label: InlayHintLabel::String(format!(":{text}")),
    kind: Some(InlayHintKind::TYPE),
    text_edits: Some(vec![TextEdit {
      range: lsp_types::Range::new(position, position),
      new_text: format!(":{text}"),
    }]),
    tooltip: None,
    padding_left: Some(false),
    padding_right: Some(false),
    data: None,
  }
}

fn type_hints(s: &Snapshot, file: FileId, within: &Span, out: &mut Vec<InlayHint>) {
  let ws = &s.ws;
  let model = ws.model(file);
  let profile = s.config.target_profile();
  let mut cached_entry = None;
  for def in &model.defs {
    let Some(m) = def.module else { continue };
    if def.span.end < within.start || def.span.start > within.end {
      continue;
    }
    let own = &model.modules[m as usize].name;
    if model.modules[m as usize].interface {
      continue;
    }
    let needs_result = def.ty.is_none()
      && matches!(
        def.kind,
        DefKind::Defun | DefKind::Defpact | DefKind::Defconst | DefKind::Defcircuit | DefKind::Definit
      );
    let needs_params = def.params.iter().any(|p| p.ty.is_none())
      && matches!(
        def.kind,
        DefKind::Defun | DefKind::Defcap | DefKind::Defpact | DefKind::Defcircuit | DefKind::Definit
      );
    if !needs_result && !needs_params {
      continue;
    }
    let lower_options = s.config.lower_options();
    let entry = cached_entry.get_or_insert_with(|| s.analyses.get(ws, file, &profile, lower_options));
    let Some(member) = entry.module(own).and_then(|a| a.interface.member(&def.name)) else {
      continue;
    };
    if needs_result && let Some(text) = inferred_result(member).as_ref().and_then(|t| annotation(t, Some(own))) {
      out.push(type_hint(model, def.name_span.end, &text));
    }
    if needs_params {
      for (p, ty) in def.params.iter().zip(&inferred_params(member)) {
        if p.ty.is_none()
          && let Some(text) = ty.as_ref().and_then(|t| annotation(t, Some(own)))
        {
          out.push(type_hint(model, p.span.end, &text));
        }
      }
    }
  }

  // Inferred type hints for unannotated `let`/`let*` bindings in range.
  for local in &model.locals {
    if local.kind != LocalKind::Let || local.ty.is_some() || local.value.is_none() {
      continue;
    }
    if local.span.end < within.start || local.span.start > within.end {
      continue;
    }
    let own = model
      .module_at(local.span.start)
      .map(|m| &model.modules[m as usize].name);
    let lower_options = s.config.lower_options();
    let entry = cached_entry.get_or_insert_with(|| s.analyses.get(ws, file, &profile, lower_options));
    let Some(lt) = inferred_local(entry, model, local) else {
      continue;
    };
    if let Some(text) = lt.fixed.as_ref().and_then(|t| annotation(t, own)) {
      out.push(type_hint(model, local.span.end, &text));
    }
  }
}

/// The parameter names of what `app` applies, if it is a definition or a
/// documented native.
fn parameter_names(ws: &Workspace, file: FileId, app: App<'_>) -> Option<Vec<String>> {
  let Some(Expr::Var(head)) = app.head() else {
    return None;
  };
  let name = head.0.tokens().filter(|t| t.kind() == K::Ident).last()?;
  match ws.symbol_at(file, name.offset())? {
    Resolved::Def(f, d) => {
      let def = ws.def(f, d);
      matches!(
        def.kind,
        DefKind::Defun | DefKind::Defcap | DefKind::Defpact | DefKind::Defcircuit | DefKind::Definit
      )
      .then(|| def.params.iter().map(|p| p.name.clone()).collect())
    },
    Resolved::Native if name.text().starts_with(|c: char| c.is_ascii_alphabetic()) => {
      let args = docs::arguments(name.text());
      (args.len() > 1 && args.len() == app.args().count()).then(|| args.iter().map(|a| a.name.to_owned()).collect())
    },
    _ => None,
  }
}

/// Whether the argument already says what the parameter is: a variable
/// of the same name, or a field `'name`.
fn self_describing(arg: Expr<'_>, param: &str) -> bool {
  match arg {
    Expr::Var(v) => matches!(v.parts(), Some(NameParts::Bare(t)) if t.text() == param),
    Expr::String(s) => s
      .token()
      .is_some_and(|t| t.kind() == K::Tick && t.text().get(1..) == Some(param)),
    _ => false,
  }
}

fn name_hints(ws: &Workspace, file: FileId, node: SyntaxNode<'_>, within: &Span, out: &mut Vec<InlayHint>) {
  let model = ws.model(file);
  for child in node.child_nodes() {
    let span = child.byte_range();
    if span.end < within.start || span.start > within.end {
      continue;
    }
    if child.kind() == K::App {
      let app = App(child);
      if let Some(names) = parameter_names(ws, file, app) {
        for (arg, name) in app.args().zip(names) {
          if self_describing(arg, &name) {
            continue;
          }
          out.push(InlayHint {
            position: model.lines.position(&model.text, arg.syntax().byte_range().start),
            label: InlayHintLabel::String(format!("{name}:")),
            kind: Some(InlayHintKind::PARAMETER),
            text_edits: None,
            tooltip: None,
            padding_left: Some(false),
            padding_right: Some(true),
            data: None,
          });
        }
      }
    }
    name_hints(ws, file, child, within, out);
  }
}

pub(crate) fn hints(s: &Snapshot, p: &InlayHintParams) -> Option<Vec<InlayHint>> {
  let ws = &s.ws;
  let file = ws.lookup(&p.text_document.uri)?;
  let model = ws.model(file);
  let within = model.offset(p.range.start)..model.offset(p.range.end);
  let mut out = Vec::new();
  if s.config.inlay_hints.types {
    type_hints(s, file, &within, &mut out);
  }
  if s.config.inlay_hints.parameter_names {
    name_hints(ws, file, model.root(), &within, &mut out);
  }
  out.sort_by_key(|h| (h.position.line, h.position.character));
  Some(out)
}

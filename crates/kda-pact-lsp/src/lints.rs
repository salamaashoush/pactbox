//! Lints: what is legal Pact but likely a mistake. Each reads the file's
//! model and the workspace's resolution, never the check pipeline, so
//! they hold for code that does not lower yet.

use kda_pact_syntax::SyntaxKind as K;
use kda_pact_syntax::ast::{Expr, NameParts, SyntaxNode};
use lsp_types::{
  Diagnostic, DiagnosticRelatedInformation, DiagnosticSeverity, DiagnosticTag, Location, NumberOrString,
};

use crate::config::{Lint, Lints};
use crate::diagnostics::{SOURCE, code};
use crate::lines::to_u32;
use crate::model::{DefKind, FileModel, LocalKind, Shadowed, Span, Target};
use crate::workspace::{FileId, Resolved, Workspace};

fn lint(model: &FileModel, span: &Span, severity: DiagnosticSeverity, code: &str, message: String) -> Diagnostic {
  Diagnostic {
    range: model.range(span),
    severity: Some(severity),
    code: Some(NumberOrString::String(code.to_owned())),
    source: Some(SOURCE.to_owned()),
    message,
    ..Diagnostic::default()
  }
}

fn unnecessary(mut d: Diagnostic) -> Diagnostic {
  d.tags = Some(vec![DiagnosticTag::UNNECESSARY]);
  d
}

pub(crate) fn lints(ws: &Workspace, file: FileId, config: Lints) -> Vec<Diagnostic> {
  let model = ws.model(file);
  let mut out = Vec::new();
  if config.is_on(Lint::UnusedLocals) {
    unused_locals(ws, file, &mut out);
  }
  if config.is_on(Lint::UnusedImports) {
    unused_imports(ws, file, &mut out);
  }
  if config.is_on(Lint::UnusedDefinitions) {
    unused_definitions(ws, file, &mut out);
  }
  if config.is_on(Lint::Shadowing) {
    shadowing(ws, file, &mut out);
  }
  if config.is_on(Lint::Unreachable) {
    unreachable(model, model.root(), &mut out);
  }
  if config.is_on(Lint::MissingDocs) {
    missing_docs(model, &mut out);
  }
  out
}

/// Whether the definition is a member some interface its module
/// implements declares, so its signature is not its own to change.
pub(crate) fn implements_member(ws: &Workspace, file: FileId, def: u32) -> bool {
  let model = ws.model(file);
  let d = &model.defs[def as usize];
  let Some(m) = d.module else { return false };
  model.modules[m as usize].implements.iter().any(|(iface, _)| {
    ws.find_module(file, iface)
      .is_some_and(|(f, i)| ws.model(f).def_in(Some(i), &d.name).is_some())
  })
}

fn unused_locals(ws: &Workspace, file: FileId, out: &mut Vec<Diagnostic>) {
  let model = ws.model(file);
  let mut used = vec![false; model.locals.len()];
  for r in &model.refs {
    if let Target::Local(l) | Target::Dynamic(l) = r.target {
      used[l as usize] = true;
    }
  }
  for (i, l) in model.locals.iter().enumerate() {
    if used[i] || l.name.starts_with('_') {
      continue;
    }
    let what = match l.kind {
      LocalKind::Let => "variable",
      LocalKind::Bind => "bound field",
      LocalKind::Lambda => "lambda parameter",
      LocalKind::Param => {
        let Some(d) = l.def else { continue };
        let def = &model.defs[d as usize];
        let checked = matches!(def.kind, DefKind::Defun | DefKind::Defcircuit | DefKind::Definit)
          && def.module.is_some_and(|m| !model.modules[m as usize].interface)
          && !implements_member(ws, file, d);
        if !checked {
          continue;
        }
        "parameter"
      },
    };
    out.push(unnecessary(lint(
      model,
      &l.span,
      DiagnosticSeverity::WARNING,
      code::UNUSED_LOCAL,
      format!("unused {what} `{}`", l.name),
    )));
  }
}

fn unused_imports(ws: &Workspace, file: FileId, out: &mut Vec<Diagnostic>) {
  let model = ws.model(file);
  for u in &model.uses {
    if u.hashed {
      continue;
    }
    let in_scope = |r: &&crate::model::Ref| match r.target {
      Target::Global { owner } => match u.owner {
        Some(_) => owner == u.owner,
        None => r.span.start > u.at,
      },
      _ => false,
    };
    if let Some(names) = &u.imports {
      for n in names {
        let used = model
          .refs
          .iter()
          .filter(in_scope)
          .any(|r| model.slice(&r.span) == n.name);
        if !used {
          out.push(unnecessary(lint(
            model,
            &n.span,
            DiagnosticSeverity::WARNING,
            code::UNUSED_IMPORT,
            format!("unused import `{}`", n.name),
          )));
        }
      }
      continue;
    }
    let Some((mf, mi)) = ws.find_module(file, &u.module) else {
      continue;
    };
    let members = ws.module_decl(mf, mi).defs.clone();
    let used = model
      .refs
      .iter()
      .filter(in_scope)
      .any(|r| matches!(ws.resolve(file, r), Some(Resolved::Def(f, d)) if f == mf && members.contains(&d)));
    if !used {
      out.push(unnecessary(lint(
        model,
        &u.span,
        DiagnosticSeverity::WARNING,
        code::UNUSED_IMPORT,
        format!("nothing from `{}` is used", u.module),
      )));
    }
  }
}

/// Constants, schemas and tables of a module that nothing in the
/// workspace refers to. Functions and capabilities are a module's
/// interface to transactions, so they are never unused.
fn unused_definitions(ws: &Workspace, file: FileId, out: &mut Vec<Diagnostic>) {
  let model = ws.model(file);
  for (i, d) in model.defs.iter().enumerate() {
    let Some(m) = d.module else { continue };
    if model.modules[m as usize].interface
      || !matches!(d.kind, DefKind::Defconst | DefKind::Defschema | DefKind::Deftable)
    {
      continue;
    }
    if ws.references(Resolved::Def(file, to_u32(i)), false).is_empty() {
      out.push(unnecessary(lint(
        model,
        &d.name_span,
        DiagnosticSeverity::HINT,
        code::UNUSED_DEFINITION,
        format!("`{}` is never used", d.name),
      )));
    }
  }
}

fn shadowing(ws: &Workspace, file: FileId, out: &mut Vec<Diagnostic>) {
  let model = ws.model(file);
  let uri = &ws.file(file).uri;
  for &(l, shadowed) in &model.shadows {
    let local = &model.locals[l as usize];
    let (what, span) = match shadowed {
      Shadowed::Local(s) => {
        let s = &model.locals[s as usize];
        let what = match s.kind {
          LocalKind::Param => "parameter",
          LocalKind::Let => "variable",
          LocalKind::Lambda => "lambda parameter",
          LocalKind::Bind => "bound field",
        };
        (what, s.span.clone())
      },
      Shadowed::Def(d) => {
        let d = &model.defs[d as usize];
        (d.kind.keyword(), d.name_span.clone())
      },
    };
    let mut d = lint(
      model,
      &local.span,
      DiagnosticSeverity::INFORMATION,
      code::SHADOWING,
      format!("`{}` shadows the {what} of the same name", local.name),
    );
    d.related_information = Some(vec![DiagnosticRelatedInformation {
      location: Location {
        uri: uri.clone(),
        range: model.range(&span),
      },
      message: format!("the shadowed {what}"),
    }]);
    out.push(d);
  }
}

/// `(enforce false ...)`, which always fails.
fn always_fails(e: Expr<'_>) -> bool {
  let Expr::App(app) = e else { return false };
  let Some(Expr::Var(head)) = app.head() else {
    return false;
  };
  matches!(head.parts(), Some(NameParts::Bare(t)) if t.text() == "enforce")
    && matches!(app.args().next(), Some(Expr::Bool(b)) if !b.value())
}

/// The natives whose arguments after the first are a body evaluated in
/// order.
fn has_body(app: kda_pact_syntax::ast::App<'_>) -> bool {
  let Some(Expr::Var(head)) = app.head() else {
    return false;
  };
  matches!(
    head.parts(),
    Some(NameParts::Bare(t)) if matches!(t.text(), "with-capability" | "with-read" | "with-default-read")
  )
}

fn unreachable(model: &FileModel, node: SyntaxNode<'_>, out: &mut Vec<Diagnostic>) {
  let body: Vec<Expr<'_>> = match node.kind() {
    K::Defun | K::Defcap | K::Defcircuit | K::Definit | K::LambdaExpr | K::LetExpr | K::Step | K::StepWithRollback => {
      node.exprs().collect()
    },
    K::App => {
      let app = kda_pact_syntax::ast::App(node);
      if has_body(app) {
        app.args().skip(1).collect()
      } else {
        Vec::new()
      }
    },
    _ => Vec::new(),
  };
  if let Some(i) = body.iter().position(|e| always_fails(*e))
    && let (Some(first), Some(last)) = (body.get(i + 1), body.last())
  {
    let span = first.syntax().byte_range().start..last.syntax().byte_range().end;
    out.push(unnecessary(lint(
      model,
      &span,
      DiagnosticSeverity::HINT,
      code::UNREACHABLE,
      "unreachable: the `(enforce false ...)` before it always fails".to_owned(),
    )));
  }
  for child in node.child_nodes() {
    unreachable(model, child, out);
  }
}

fn missing_docs(model: &FileModel, out: &mut Vec<Diagnostic>) {
  for m in &model.modules {
    if m.docs.is_none() {
      let what = if m.interface { "interface" } else { "module" };
      out.push(lint(
        model,
        &m.name_span,
        DiagnosticSeverity::INFORMATION,
        code::MISSING_DOCS,
        format!("{what} `{}` has no documentation", m.name),
      ));
    }
  }
  for d in &model.defs {
    if d.docs.is_none() && d.module.is_some() {
      out.push(lint(
        model,
        &d.name_span,
        DiagnosticSeverity::INFORMATION,
        code::MISSING_DOCS,
        format!("`{}` has no documentation", d.name),
      ));
    }
  }
}
